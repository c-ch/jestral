use std::collections::HashMap;
use std::io::Cursor;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageFormat, ImageReader};
use laravel::storage::{self, FileResponse};
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::task;
use tokio::sync::Semaphore;

use crate::models::Release;
use crate::tag;

const DISK: &str = "covers";
const COVER_SIZE: u32 = 500;
const JPEG_QUALITY: u8 = 80;

/// Covers resized from the pictures embedded in the files, kept on the `covers` disk.
pub struct CoverCache {
    music_dir: PathBuf,
    permits: Arc<Semaphore>,
    // Release uuid -> cover version whose recordings had no usable embedded cover.
    missing: Mutex<HashMap<Uuid, i64>>,
}

impl CoverCache {
    pub fn new(music_dir: PathBuf) -> Self {
        let permits = std::thread::available_parallelism().map_or(1, NonZero::get);
        Self { music_dir, permits: Arc::new(Semaphore::new(permits)), missing: Mutex::default() }
    }

    /// A file response for the release's current cached cover, if it has one.
    pub async fn response(&self, release: &Release) -> laravel::Result<Option<FileResponse>> {
        let version = release.cover_version();
        if self.missing.lock().unwrap().get(&release.uuid) == Some(&version) {
            return Ok(None);
        }
        let disk = storage::disk(DISK)?;
        let bucket = bucket(release.uuid);
        let prefix = format!("{bucket}/{}-", release.uuid);
        let path = format!("{prefix}{version}-{COVER_SIZE}.jpg");
        if disk.exists(&path).await? {
            return Ok(Some(disk.response(&path)?));
        }

        let Some(embedded) = find_embedded(release, &self.music_dir).await? else {
            self.missing.lock().unwrap().insert(release.uuid, version);
            return Ok(None);
        };
        // Owned and moved into the task, so a cancelled request can't free its permit while the
        // work goes on.
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .unwrap_or_else(|_| unreachable!("the semaphore is never closed"));
        let cover = task::spawn_blocking(move || {
            let _permit = permit;
            render_cover(embedded)
        })
        .await??;
        let Some(data) = cover else {
            self.missing.lock().unwrap().insert(release.uuid, version);
            return Ok(None);
        };

        self.missing.lock().unwrap().remove(&release.uuid);
        disk.put(&path, data).await?;
        let earlier: Vec<String> = disk.files(&bucket).try_collect().await?;
        for earlier in
            earlier.into_iter().filter(|earlier| earlier.starts_with(&prefix) && *earlier != path)
        {
            disk.delete(&earlier).await?;
        }
        Ok(Some(disk.response(&path)?))
    }
}

fn bucket(uuid: Uuid) -> String {
    format!("{:02x}", uuid.as_bytes()[0])
}

async fn find_embedded(release: &Release, music_dir: &Path) -> laravel::Result<Option<Vec<u8>>> {
    for relative in release.present_recording_paths().await? {
        let path = music_dir.join(relative);
        // A file that can't be read, or that makes the reader panic, is skipped, since another
        // may have a cover.
        if let Ok(Ok(Some(picture))) = task::spawn_blocking(move || tag::cover(&path)).await {
            return Ok(Some(picture.into_data()));
        }
    }
    Ok(None)
}

fn render_cover(data: Vec<u8>) -> anyhow::Result<Option<Vec<u8>>> {
    use image::ImageDecoder;

    let reader = ImageReader::new(Cursor::new(&data)).with_guessed_format()?;
    let format = reader.format();
    let Ok(mut decoder) = reader.into_decoder() else {
        return Ok(None);
    };
    let (width, height) = decoder.dimensions();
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
    let image =
        if fits { image } else { image.resize(COVER_SIZE, COVER_SIZE, FilterType::Triangle) };

    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY).encode_image(&image.into_rgb8())?;
    Ok(Some(jpeg))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use image::ExtendedColorType;
    use laravel::Application;
    use laravel::storage::FakeDisk;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::tag::{ItemKey, ItemValue, TagItem};
    use tempfile::TempDir;

    use super::*;
    use crate::scanner::{self, FileSystem, ScanMode};

    struct TestRelease {
        dir: TempDir,
        disk: FakeDisk,
        id: i64,
        uuid: Uuid,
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
            let release = Self { dir, disk, id: 0, uuid: Uuid::nil() };
            release.scan().await;
            let record = Release::query().first().await.unwrap().unwrap();
            Self { id: record.id, uuid: record.uuid, ..release }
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

        async fn version(&self) -> i64 {
            self.release().await.unwrap().cover_version()
        }

        async fn cover(&self) -> Option<Vec<u8>> {
            let release = self.release().await.unwrap();
            let _ = CoverCache::new(self.music_dir()).response(&release).await.unwrap()?;
            let [path] = self.cached_files().await.try_into().unwrap();
            Some(self.disk.get(&path).await.unwrap().to_vec())
        }

        async fn cached_files(&self) -> Vec<String> {
            let bucket = bucket(self.uuid);
            let prefix = format!("{bucket}/{}-", self.uuid);
            let mut names: Vec<String> = self
                .disk
                .files(&bucket)
                .try_collect::<Vec<String>>()
                .await
                .unwrap()
                .into_iter()
                .filter(|name| name.starts_with(&prefix))
                .collect();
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
    /// EXPECTED: no cover, and a second lookup remembers the miss until the
    /// release is saved again.
    #[laravel::test(app = crate::testing::create)]
    async fn no_cover(_app: Application) {
        let release = TestRelease::new(&[None, None]).await;
        let cache = CoverCache::new(release.music_dir());
        let record = release.release().await.unwrap();
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);

        assert!(cache.response(&record).await.unwrap().is_none());

        // Adding a picture without rescanning keeps the same cover version, so the cached miss stays.
        let added = encode(ImageFormat::Jpeg, 2, 2);
        tag::write(&path, |tag| {
            tag.push_picture(picture(&added));
        })
        .unwrap();
        set_mtime(&path, 1800);
        assert!(cache.response(&record).await.unwrap().is_none());

        // Rescanning saves the release with a new cover version and clears the miss.
        release.scan().await;
        let updated = release.release().await.unwrap();
        assert!(cache.response(&updated).await.unwrap().is_some());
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
    /// EXPECTED: no cached cover, and nothing is stored.
    #[laravel::test(app = crate::testing::create)]
    async fn undecodable_embedded_cover_has_no_cover(_app: Application) {
        let release = TestRelease::new(&[Some(b"not an image".as_slice())]).await;

        assert_eq!(release.cover().await, None);
        assert_eq!(release.cached_files().await, Vec::<String>::new());
    }

    /// GIVEN: a release whose cover was cached, then its stored file was
    /// changed.
    ///
    /// EXPECTED: the cached cover is the stored file, not made again.
    #[laravel::test(app = crate::testing::create)]
    async fn cached_cover_is_served_from_the_cache(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 1000, 1000))]).await;
        release.cover().await.unwrap();
        let [path] = release.cached_files().await.try_into().unwrap();
        release.disk.put(&path, "stored").await.unwrap();

        assert_eq!(release.cover().await, Some(b"stored".to_vec()));
    }

    /// GIVEN: a release whose cover was cached, then its picture changed,
    /// its mtime trusted by each scan.
    ///
    /// EXPECTED: the cover is cached again from the new picture and the old
    /// one is removed.
    #[laravel::test(app = crate::testing::create)]
    async fn changed_embedded_cover_replaces_the_cover(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 1000, 1000))]).await;
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);
        release.scan().await;
        release.cover().await.unwrap();

        tag::write(&path, |tag| {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(picture(&encode(ImageFormat::Png, 1000, 600)));
        })
        .unwrap();
        set_mtime(&path, 1800);
        release.scan().await;
        let cover = release.cover().await.unwrap();

        assert_eq!(describe(&cover), (ImageFormat::Jpeg, 500, 300));
        let version = release.version().await;
        let uuid = release.uuid.to_string();
        assert_eq!(
            release.cached_files().await,
            [format!("{}/{uuid}-{version}-500.jpg", &uuid[..2])]
        );
    }

    /// GIVEN: a release whose cover shares a bucket with another release's
    /// cover, then its picture changes and is scanned again.
    ///
    /// EXPECTED: the other release's cover in the same bucket is untouched.
    #[laravel::test(app = crate::testing::create)]
    async fn replacing_a_cover_keeps_other_covers_in_the_same_bucket(_app: Application) {
        let release = TestRelease::new(&[Some(&encode(ImageFormat::Png, 1000, 1000))]).await;
        let path = release.music_dir().join("01.flac");
        set_mtime(&path, 3600);
        release.scan().await;
        release.cover().await.unwrap();

        let mut other_bytes = *release.uuid.as_bytes();
        other_bytes[15] ^= 1;
        let other_uuid = Uuid::from_bytes(other_bytes);
        let other = format!("{}/{other_uuid}-1-500.jpg", bucket(release.uuid));
        release.disk.put(&other, "other").await.unwrap();

        tag::write(&path, |tag| {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(picture(&encode(ImageFormat::Png, 1000, 600)));
        })
        .unwrap();
        set_mtime(&path, 1800);
        release.scan().await;
        release.cover().await.unwrap();

        assert!(release.disk.exists(&other).await.unwrap());
    }
}
