use std::collections::HashMap;
use std::io::Cursor;
use std::num::NonZero;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageFormat, ImageReader};
use laravel::db;
use laravel::storage::{self, Disk, FileResponse};
use laravel::task;
use tokio::sync::{Semaphore, watch};

use crate::models::Release;
use crate::tag;

const DISK: &str = "covers";
const COVER_SIZE: u32 = 500;
const JPEG_QUALITY: u8 = 80;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct InFlightKey {
    release_id: i64,
    cover_version: i64,
}

#[derive(Clone)]
enum Resolved {
    Pending,
    Missing,
    Cached(String),
}

type InFlightMap = HashMap<InFlightKey, watch::Sender<Resolved>>;

/// Covers resized from the pictures embedded in the files, kept on the `covers` disk.
pub struct CoverCache {
    music_dir: PathBuf,
    permits: Arc<Semaphore>,
    in_flight: Mutex<InFlightMap>,
}

impl CoverCache {
    pub fn new(music_dir: PathBuf) -> Self {
        let cores = std::thread::available_parallelism().map_or(1, NonZero::get);
        let permits = (cores / 2).max(1);
        Self { music_dir, permits: Arc::new(Semaphore::new(permits)), in_flight: Mutex::default() }
    }

    /// A file response for the release's current cached cover, if it has one.
    pub async fn response(&self, release: &Release) -> laravel::Result<Option<FileResponse>> {
        let Some(version) = release.cover_version else {
            return Ok(None);
        };
        let disk = storage::disk(DISK)?;
        if let Some(hash) = release.cover_hash.as_deref() {
            let path = cover_path(hash);
            if disk.exists(&path).await? {
                return Ok(Some(disk.response(&path)?));
            }
        }

        let key = InFlightKey { release_id: release.id, cover_version: version };
        loop {
            let subscriber = {
                let mut in_flight = lock_in_flight(&self.in_flight);
                match in_flight.get(&key) {
                    Some(sender) => Some(sender.subscribe()),
                    None => {
                        let (sender, _) = watch::channel(Resolved::Pending);
                        in_flight.insert(key, sender);
                        None
                    }
                }
            };

            if let Some(mut rx) = subscriber {
                let resolved = match rx.wait_for(|state| !matches!(state, Resolved::Pending)).await
                {
                    Ok(state) => state.clone(),
                    Err(_) => continue,
                };
                match resolved {
                    Resolved::Missing => return Ok(None),
                    Resolved::Cached(hash) => {
                        let path = cover_path(&hash);
                        if disk.exists(&path).await? {
                            return Ok(Some(disk.response(&path)?));
                        }
                    }
                    Resolved::Pending => {}
                }
                continue;
            }

            let _guard = InFlightGuard { in_flight: &self.in_flight, key };
            let hash = self.resolve(release, version, &disk).await?;
            let resolved = match &hash {
                Some(hash) => Resolved::Cached(hash.clone()),
                None => Resolved::Missing,
            };
            if let Some(sender) = lock_in_flight(&self.in_flight).get(&key) {
                sender.send_replace(resolved);
            }
            return match hash {
                Some(hash) => Ok(Some(disk.response(&cover_path(&hash))?)),
                None => Ok(None),
            };
        }
    }

    async fn resolve(
        &self,
        release: &Release,
        version: i64,
        disk: &Disk,
    ) -> laravel::Result<Option<String>> {
        if let Some(state) = stored_cover_state(release.id).await? {
            if state.cover_version.is_none() {
                return Ok(None);
            }
            if state.cover_version == Some(version)
                && let Some(hash) = state.cover_hash
                && disk.exists(&cover_path(&hash)).await?
            {
                return Ok(Some(hash));
            }
        }

        let paths: Vec<PathBuf> = release
            .present_recording_paths()
            .await?
            .into_iter()
            .map(|relative| self.music_dir.join(relative))
            .collect();
        if paths.is_empty() {
            save_cover_state(release.id, version, None).await?;
            return Ok(None);
        }

        // Owned and moved into the blocking tasks, so a cancelled request can't free its permit
        // while the work goes on.
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .unwrap_or_else(|_| unreachable!("the semaphore is never closed"));
        let (embedded, permit) = task::spawn_blocking(move || {
            let embedded = find_embedded(&paths);
            (embedded, permit)
        })
        .await?;

        let Some((hash, embedded)) = embedded else {
            drop(permit);
            save_cover_state(release.id, version, None).await?;
            return Ok(None);
        };

        let path = cover_path(&hash);
        if disk.exists(&path).await? {
            drop(permit);
        } else {
            let rendered = task::spawn_blocking(move || {
                let _permit = permit;
                render_cover(embedded)
            })
            .await??;
            let Some(data) = rendered else {
                save_cover_state(release.id, version, None).await?;
                return Ok(None);
            };
            disk.put(&path, data).await?;
        }

        save_cover_state(release.id, version, Some(&hash)).await?;
        Ok(Some(hash))
    }
}

struct InFlightGuard<'a> {
    in_flight: &'a Mutex<InFlightMap>,
    key: InFlightKey,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        lock_in_flight(self.in_flight).remove(&self.key);
    }
}

fn lock_in_flight(in_flight: &Mutex<InFlightMap>) -> MutexGuard<'_, InFlightMap> {
    in_flight
        .lock()
        .unwrap_or_else(|_| unreachable!("the in-flight lock is never held across a panic"))
}

#[derive(db::FromRow)]
struct CoverState {
    cover_version: Option<i64>,
    cover_hash: Option<String>,
}

async fn stored_cover_state(release_id: i64) -> laravel::Result<Option<CoverState>> {
    db::query!("SELECT cover_version, cover_hash FROM releases WHERE id = {release_id}")
        .select_one_as()
        .await
}

async fn save_cover_state(
    release_id: i64,
    cover_version: i64,
    hash: Option<&str>,
) -> laravel::Result<()> {
    let next_version = hash.map(|_| cover_version);
    db::query!(
        "UPDATE releases SET cover_version = {next_version}, cover_hash = {hash}
         WHERE id = {release_id} AND cover_version = {cover_version}"
    )
    .statement()
    .await?;
    Ok(())
}

fn cover_path(hash: &str) -> String {
    format!("{}/{hash}-{COVER_SIZE}.jpg", &hash[..2])
}

fn find_embedded(paths: &[PathBuf]) -> Option<(String, Vec<u8>)> {
    for path in paths {
        // A file that can't be read, or that makes the reader panic, is skipped, since another
        // may have a cover.
        let result = panic::catch_unwind(AssertUnwindSafe(|| tag::cover(path)));
        if let Ok(Ok(Some(picture))) = result {
            let data = picture.into_data();
            let hash = blake3::hash(&data).to_hex().to_string();
            return Some((hash, data));
        }
    }
    None
}

fn render_cover(data: Vec<u8>) -> anyhow::Result<Option<Vec<u8>>> {
    use image::{ImageDecoder, ImageEncoder};

    let reader = ImageReader::new(Cursor::new(&data)).with_guessed_format()?;
    let format = reader.format();
    let Ok(mut decoder) = reader.into_decoder() else {
        return Ok(None);
    };
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Ok(None);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let fits = width.max(height) <= COVER_SIZE;
    if fits && format == Some(ImageFormat::Jpeg) && orientation == Orientation::NoTransforms {
        // The decoder borrows the bytes until it is dropped.
        drop(decoder);
        return Ok(Some(data));
    }

    let Ok(mut image) = DynamicImage::from_decoder(decoder) else {
        return Ok(None);
    };
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > COVER_SIZE {
        image = image.resize(COVER_SIZE, COVER_SIZE, FilterType::CatmullRom);
    }
    let rgb = image.into_rgb8();

    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY).write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        ExtendedColorType::Rgb8,
    )?;
    Ok(Some(jpeg))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use laravel::Application;
    use laravel::storage::FakeDisk;
    use laravel::stream::TryStreamExt;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::tag::{ItemKey, ItemValue, TagItem};
    use tempfile::TempDir;

    use super::*;
    use crate::scanner::{self, FileSystem, ScanMode};

    struct TestRelease {
        dir: TempDir,
        disk: FakeDisk,
        id: i64,
    }

    impl TestRelease {
        async fn new(covers: &[Option<&[u8]>]) -> Self {
            let disk = storage::fake(DISK).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let music_dir = dir.path().join("music");
            fs::create_dir(&music_dir).unwrap();
            for (index, cover) in covers.iter().enumerate() {
                let number = index + 1;
                let path = music_dir.join(format!("{number:02}.flac"));
                fs::copy(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join(format!("fixtures/audio/tone{number}.flac")),
                    &path,
                )
                .unwrap();
                tag::write(&path, |tag| {
                    let text = |key, value: &str| TagItem::new(key, ItemValue::Text(value.into()));
                    tag.push(text(ItemKey::AlbumTitle, "Abbey Road"));
                    tag.push(text(ItemKey::AlbumArtist, "The Beatles"));
                    tag.push(text(ItemKey::TrackNumber, &number.to_string()));
                    if let Some(data) = cover {
                        tag.push_picture(picture(data));
                    }
                })
                .unwrap();
            }
            let release = Self { dir, disk, id: 0 };
            release.scan().await;
            let record = Release::query().first().await.unwrap().unwrap();
            Self { id: record.id, ..release }
        }

        fn music_dir(&self) -> PathBuf {
            self.dir.path().join("music")
        }

        async fn scan(&self) {
            let failures = scanner::scan(FileSystem::new(self.music_dir()), ScanMode::Incremental)
                .await
                .unwrap()
                .failures;
            assert!(failures.is_empty(), "{failures:?}");
        }

        async fn release(&self) -> Option<Release> {
            Release::find(self.id).await.unwrap()
        }

        async fn version(&self) -> Option<i64> {
            self.release().await.unwrap().cover_version
        }

        async fn cover(&self) -> Option<Vec<u8>> {
            let release = self.release().await.unwrap();
            let _ = CoverCache::new(self.music_dir()).response(&release).await.unwrap()?;
            let updated = self.release().await.unwrap();
            let hash = updated.cover_hash.as_deref()?;
            Some(self.disk.get(&cover_path(hash)).await.unwrap().to_vec())
        }

        async fn cached_files(&self) -> Vec<String> {
            let mut names: Vec<String> = self.disk.all_files("").try_collect().await.unwrap();
            names.sort();
            names
        }
    }

    fn encode(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        DynamicImage::new_rgb8(width, height)
            .write_to(&mut Cursor::new(&mut data), format)
            .unwrap();
        data
    }

    fn rotated_jpeg(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;

        let exif = [
            b"II*\0".as_slice(),
            &8u32.to_le_bytes(),
            &1u16.to_le_bytes(),
            &0x0112u16.to_le_bytes(),
            &3u16.to_le_bytes(),
            &1u32.to_le_bytes(),
            &[Orientation::Rotate90.to_exif(), 0, 0, 0],
            &0u32.to_le_bytes(),
        ]
        .concat();
        let mut data = Vec::new();
        let mut encoder = JpegEncoder::new(&mut data);
        encoder.set_exif_metadata(exif).unwrap();
        let pixels = DynamicImage::new_rgb8(width, height).into_rgb8();
        encoder.write_image(&pixels, width, height, ExtendedColorType::Rgb8).unwrap();
        data
    }

    fn describe(data: &[u8]) -> (ImageFormat, u32, u32) {
        let image = image::load_from_memory(data).unwrap();
        (image::guess_format(data).unwrap(), image.width(), image.height())
    }

    fn picture(data: &[u8]) -> Picture {
        Picture::unchecked(data.to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Jpeg)
            .build()
    }

    fn set_mtime(path: &Path, seconds: u64) {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds)).unwrap();
    }

    /// GIVEN: a release with a 1000×600 PNG embedded cover.
    ///
    /// EXPECTED: a JPEG shrunk to fit 500 pixels, keeping its shape.
    #[laravel::test(app = crate::testing::create)]
    async fn large_cover_is_shrunk(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 1000, 600))]).await;

        let cover = release.cover().await.unwrap();

        assert_eq!(describe(&cover), (ImageFormat::Jpeg, 500, 300));
    }

    /// GIVEN: a release with a 300×200 PNG embedded cover.
    ///
    /// EXPECTED: a JPEG of the same size, not enlarged.
    #[laravel::test(app = crate::testing::create)]
    async fn small_cover_is_not_enlarged(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 300, 200))]).await;

        let cover = release.cover().await.unwrap();

        assert_eq!(describe(&cover), (ImageFormat::Jpeg, 300, 200));
    }

    /// GIVEN: a release with a 500×400 JPEG without EXIF rotation.
    ///
    /// EXPECTED: the embedded JPEG is kept as it is.
    #[laravel::test(app = crate::testing::create)]
    async fn small_jpeg_is_kept_as_is(_app: Application) {
        let embedded = encode(ImageFormat::Jpeg, 500, 400);
        let release = TestRelease::new(&[Some(&embedded)]).await;

        assert_eq!(release.cover().await, Some(embedded));
    }

    /// GIVEN: a release with an 800×400 JPEG, then a 400×200 JPEG, whose EXIF
    /// data says to rotate them 90°.
    ///
    /// EXPECTED: both are rotated, to 250×500 and 200×400.
    #[laravel::test(app = crate::testing::create)]
    async fn orientation_is_applied(_app: Application) {
        let release = TestRelease::new(&[Some(&rotated_jpeg(800, 400))]).await;
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);
        release.scan().await;
        let large = release.cover().await.unwrap();
        assert_eq!(describe(&large), (ImageFormat::Jpeg, 250, 500));

        tag::write(&path, |tag| {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(picture(&rotated_jpeg(400, 200)));
        })
        .unwrap();
        set_mtime(&path, 1800);
        release.scan().await;
        let small = release.cover().await.unwrap();
        assert_eq!(describe(&small), (ImageFormat::Jpeg, 200, 400));
    }

    /// GIVEN: a release whose first recording has no picture, while the second
    /// and third each have one.
    ///
    /// EXPECTED: the cover is the picture of the second recording.
    #[laravel::test(app = crate::testing::create)]
    async fn first_file_with_a_cover(_app: Application) {
        let second = encode(ImageFormat::Jpeg, 2, 2);
        let third = encode(ImageFormat::Jpeg, 3, 3);
        let release = TestRelease::new(&[None, Some(&second), Some(&third)]).await;

        assert_eq!(release.cover().await, Some(second));
    }

    /// GIVEN: a release of two recordings with pictures, then the first loses
    /// its track number.
    ///
    /// EXPECTED: the cover is the picture of the first recording, then of the
    /// other, since a recording without a track number is listed last.
    #[laravel::test(app = crate::testing::create)]
    async fn cover_follows_the_order_of_the_recordings(_app: Application) {
        let first = encode(ImageFormat::Jpeg, 1, 1);
        let second = encode(ImageFormat::Jpeg, 2, 2);
        let release = TestRelease::new(&[Some(&first), Some(&second)]).await;
        assert_eq!(release.cover().await, Some(first));

        tag::write(&release.music_dir().join("01.flac"), |tag| {
            tag.remove_key(ItemKey::TrackNumber);
        })
        .unwrap();
        release.scan().await;

        assert_eq!(release.cover().await, Some(second));
    }

    /// GIVEN: a release whose first recording has a picture, but its file can't
    /// be read any more.
    ///
    /// EXPECTED: the file is skipped, so the cover is the picture of the
    /// second recording.
    #[laravel::test(app = crate::testing::create)]
    async fn unreadable_file_is_skipped(_app: Application) {
        let first = encode(ImageFormat::Jpeg, 1, 1);
        let second = encode(ImageFormat::Jpeg, 2, 2);
        let release = TestRelease::new(&[Some(&first), Some(&second)]).await;
        fs::write(release.music_dir().join("01.flac"), b"not audio").unwrap();

        assert_eq!(release.cover().await, Some(second));
    }

    /// GIVEN: a release without a picture in any file, then a picture is added
    /// to its file before and after a rescan.
    ///
    /// EXPECTED: no cover, and the miss persists across fresh cache instances
    /// until the release is saved again.
    #[laravel::test(app = crate::testing::create)]
    async fn no_cover(_app: Application) {
        let release = TestRelease::new(&[None, None]).await;
        let record = release.release().await.unwrap();
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);

        assert!(CoverCache::new(release.music_dir()).response(&record).await.unwrap().is_none());
        let after_miss = release.release().await.unwrap();
        assert_eq!(after_miss.cover_version, None);
        assert_eq!(after_miss.cover_hash, None);

        // Adding a picture without rescanning keeps the persisted miss, even on a fresh cache.
        let added = encode(ImageFormat::Jpeg, 2, 2);
        tag::write(&path, |tag| {
            tag.push_picture(picture(&added));
        })
        .unwrap();
        set_mtime(&path, 1800);
        assert!(CoverCache::new(release.music_dir()).response(&record).await.unwrap().is_none());
        assert!(
            CoverCache::new(release.music_dir()).response(&after_miss).await.unwrap().is_none()
        );

        // Rescanning restores cover_version and picks up the new picture.
        release.scan().await;
        let updated = release.release().await.unwrap();
        assert!(updated.cover_version.is_some());
        assert!(CoverCache::new(release.music_dir()).response(&updated).await.unwrap().is_some());
        assert!(release.release().await.unwrap().cover_hash.is_some());
    }

    /// GIVEN: a release id that no release has.
    ///
    /// EXPECTED: no cover.
    #[laravel::test(app = crate::testing::create)]
    async fn unknown_release(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Jpeg, 1, 1))]).await;
        let unknown = Release {
            id: release.id + 1,
            uuid: laravel::str::uuid(),
            ..release.release().await.unwrap()
        };

        let cover = CoverCache::new(release.music_dir()).response(&unknown).await.unwrap();

        assert!(cover.is_none());
    }

    /// GIVEN: a release scanned twice without changes, then again after the
    /// picture of its file changed, its mtime trusted by each scan.
    ///
    /// EXPECTED: the version of the cover stays the same until the picture
    /// changes, then changes with it.
    #[laravel::test(app = crate::testing::create)]
    async fn changed_picture_changes_the_version(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Jpeg, 1, 1))]).await;
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);
        release.scan().await;
        let before = release.version().await;
        release.scan().await;
        assert_eq!(release.version().await, before);

        let second = encode(ImageFormat::Jpeg, 2, 2);
        tag::write(&path, |tag| {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(picture(&second));
        })
        .unwrap();
        set_mtime(&path, 1800);
        release.scan().await;

        assert_ne!(release.version().await, before);
        assert_eq!(release.cover().await, Some(second));
    }

    /// GIVEN: a release whose picture isn't an image.
    ///
    /// EXPECTED: no cached cover, nothing is stored, and the miss is persisted.
    #[laravel::test(app = crate::testing::create)]
    async fn undecodable_embedded_cover_has_no_cover(_app: Application) {
        let release = TestRelease::new(&[Some(b"not an image".as_slice())]).await;

        assert_eq!(release.cover().await, None);
        assert_eq!(release.cached_files().await, Vec::<String>::new());
        assert_eq!(release.release().await.unwrap().cover_version, None);
    }

    /// GIVEN: a release whose cover was cached, then its stored file was
    /// changed.
    ///
    /// EXPECTED: the cached cover is the stored file, not made again — even
    /// after another tag on the file changes and triggers a rescan.
    #[laravel::test(app = crate::testing::create)]
    async fn cached_cover_is_served_from_the_cache(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 1000, 1000))]).await;
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);
        release.scan().await;
        release.cover().await.unwrap();
        let [cached] = release.cached_files().await.try_into().unwrap();
        release.disk.put(&cached, "stored").await.unwrap();

        assert_eq!(release.cover().await, Some(b"stored".to_vec()));

        // Editing a non-cover tag skips re-encoding because the embedded bytes hash to the same file.
        tag::write(&path, |tag| {
            tag.push(TagItem::new(ItemKey::TrackTitle, ItemValue::Text("Come Together".into())));
        })
        .unwrap();
        set_mtime(&path, 1800);
        release.scan().await;
        assert_eq!(release.cover().await, Some(b"stored".to_vec()));
    }

    /// GIVEN: a release whose cover was cached, then its picture changed and
    /// was scanned again.
    ///
    /// EXPECTED: the new cover is cached under its new content hash.
    #[laravel::test(app = crate::testing::create)]
    async fn changed_embedded_cover_caches_new_file(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 1000, 1000))]).await;
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);
        release.scan().await;
        release.cover().await.unwrap();
        let old_hash = release.release().await.unwrap().cover_hash.unwrap();

        let new_png = encode(ImageFormat::Png, 1000, 600);
        let new_hash = blake3::hash(&new_png).to_hex().to_string();
        tag::write(&path, |tag| {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(picture(&new_png));
        })
        .unwrap();
        set_mtime(&path, 1800);
        release.scan().await;
        let cover = release.cover().await.unwrap();

        assert_eq!(describe(&cover), (ImageFormat::Jpeg, 500, 300));
        assert_ne!(old_hash, new_hash);
        assert_eq!(release.release().await.unwrap().cover_hash.as_deref(), Some(new_hash.as_str()));
        assert!(release.disk.exists(&cover_path(&new_hash)).await.unwrap());
    }

    /// GIVEN: two releases sharing the exact same embedded picture.
    ///
    /// EXPECTED: both releases serve the cover from a single file on disk.
    #[laravel::test(app = crate::testing::create)]
    async fn identical_covers_share_one_cached_file(_app: Application) {
        let disk = storage::fake(DISK).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let music_dir = dir.path().join("music");
        fs::create_dir(&music_dir).unwrap();
        let art = encode(ImageFormat::Png, 800, 800);
        for (index, album) in [(1, "Album One"), (2, "Album Two")] {
            let path = music_dir.join(format!("{index:02}.flac"));
            fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("fixtures/audio/tone{index}.flac")),
                &path,
            )
            .unwrap();
            tag::write(&path, |tag| {
                let text = |key, value: &str| TagItem::new(key, ItemValue::Text(value.into()));
                tag.push(text(ItemKey::AlbumTitle, album));
                tag.push(text(ItemKey::AlbumArtist, "Artist"));
                tag.push_picture(picture(&art));
            })
            .unwrap();
        }
        scanner::scan(FileSystem::new(music_dir.clone()), ScanMode::Incremental).await.unwrap();

        let releases = Release::query().get().await.unwrap();
        assert_eq!(releases.len(), 2);
        let cache = CoverCache::new(music_dir);
        for release in &releases {
            assert!(cache.response(release).await.unwrap().is_some());
        }

        let files: Vec<String> = disk.all_files("").try_collect().await.unwrap();
        assert_eq!(files.len(), 1);
    }

    /// GIVEN: concurrent requests for the same uncached release.
    ///
    /// EXPECTED: all succeed and share the single cached file.
    #[laravel::test(app = crate::testing::create)]
    async fn concurrent_requests_deduplicate(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 900, 900))]).await;
        let record = release.release().await.unwrap();
        let cache = Arc::new(CoverCache::new(release.music_dir()));

        let results = task::try_join!(
            cache.response(&record),
            cache.response(&record),
            cache.response(&record),
            cache.response(&record),
        )
        .unwrap();

        assert!(results.0.is_some());
        assert!(results.1.is_some());
        assert!(results.2.is_some());
        assert!(results.3.is_some());
        assert_eq!(release.cached_files().await.len(), 1);
    }
}
