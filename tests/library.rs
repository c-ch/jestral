use std::fs;
use std::io::Cursor;
use std::path::Path;

use app::jobs::ScanLibrary;
use app::models::{
    Artist, Credit, CreditArtist, LibraryScan, Listen, Recording, Release, ReleaseType, Role,
    ScanStatus, User,
};
use app::scanner::{self, FileSystem, ScanMode};
use app::services::CoverCache;
use image::{DynamicImage, ImageFormat};
use laravel::model::{create, joined};
use laravel::str;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue, storage};
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem};
use serde_json::Value;

async fn scan() -> laravel::Result<()> {
    ScanLibrary::run(ScanMode::Incremental).await?.expect("no scan is running");
    Ok(())
}

async fn recording_of(path: &str) -> laravel::Result<Recording> {
    let recording = Recording::query()
        .filter(Recording::path.eq(path))
        .first()
        .await?
        .expect("the file was scanned");
    Ok(recording)
}

#[laravel::test]
async fn a_scan_fills_the_library_and_finishes(app: Application) -> laravel::Result<()> {
    let _ = &app;
    scan().await?;

    let scan = LibraryScan::latest().await?.expect("a scan was recorded");
    assert_eq!(scan.status, ScanStatus::Finished);
    assert!(scan.files_found > 0);
    assert!(Release::query().count().await? > 0);

    Ok(())
}

#[laravel::test]
async fn a_second_scan_is_refused_while_one_runs(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let _queue = queue::fake();

    assert!(ScanLibrary::queue(ScanMode::Incremental).await?.is_some());
    assert!(ScanLibrary::queue(ScanMode::Full).await?.is_none());
    assert!(ScanLibrary::run(ScanMode::Incremental).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn releases_are_listed_with_their_album_artists(app: Application) -> laravel::Result<()> {
    scan().await?;
    let user = User::factory().create().await?;

    app.get("/releases")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Releases/Index")
        .has("releases.data")
        .has("releases.data.0.cover_version")
        .has("releases.links");

    Ok(())
}

#[laravel::test]
async fn a_bad_sort_falls_back_to_the_default(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/releases?sort=bogus&order=sideways").acting_as(&user).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn releases_can_be_sorted_by_release_date(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    create!(Release::factory() {
        title: "Reissue 1995",
        original_date: "1995-05-01",
        date: "2020-01-01",
    })
    .await?;
    create!(Release::factory() { title: "2005", date: "2005-03-10" }).await?;
    create!(Release::factory() { title: "Undated" }).await?;

    for (order, expected) in [
        ("desc", ["2005", "Reissue 1995", "Undated"]),
        ("asc", ["Reissue 1995", "2005", "Undated"]),
    ] {
        app.get(format!("/releases?sort=date&order={order}"))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("sort", "date")
            .equals("order", order)
            .satisfies("releases.data", move |releases: Vec<Value>| titles(&releases) == expected);
    }

    Ok(())
}

#[laravel::test]
async fn releases_can_be_sorted_by_listens(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let other_user = User::factory().create().await?;

    let heavy = create!(Release::factory() { title: "Heavy" }).await?;
    let heavy_a = create!(Recording::factory() { release: &heavy }).await?;
    let heavy_b = create!(Recording::factory() { release: &heavy }).await?;
    let long = create!(Release::factory() { title: "Long" }).await?;
    let long_track = create!(Recording::factory() { release: &long }).await?;
    let unplayed_a = create!(Release::factory() { title: "Unplayed A" }).await?;
    let unplayed_a_track = create!(Recording::factory() { release: &unplayed_a }).await?;
    create!(Release::factory() { title: "Unplayed B" }).await?;

    let now = laravel::now().timestamp();
    create!(Listen::factory() {
        user: &user,
        recording: &heavy_a,
        started_at: now - 50.minutes(),
        played_seconds: 100,
    })
    .await?;
    create!(Listen::factory() {
        user: &user,
        recording: &heavy_a,
        started_at: now - 40.minutes(),
        played_seconds: 100,
    })
    .await?;
    create!(Listen::factory() {
        user: &user,
        recording: &heavy_b,
        started_at: now - 30.minutes(),
        played_seconds: 100,
    })
    .await?;
    create!(Listen::factory() {
        user: &user,
        recording: &long_track,
        started_at: now - 20.minutes(),
        played_seconds: 500,
    })
    .await?;
    create!(Listen::factory() {
        user: &other_user,
        recording: &unplayed_a_track,
        started_at: now - 1.minutes(),
        played_seconds: 1000,
    })
    .await?;

    let cases = [
        ("play_count", "desc", ["Heavy", "Long", "Unplayed A", "Unplayed B"]),
        ("play_count", "asc", ["Unplayed B", "Unplayed A", "Long", "Heavy"]),
        ("play_time", "desc", ["Long", "Heavy", "Unplayed A", "Unplayed B"]),
        ("play_time", "asc", ["Unplayed B", "Unplayed A", "Heavy", "Long"]),
        ("last_played", "desc", ["Long", "Heavy", "Unplayed A", "Unplayed B"]),
        ("last_played", "asc", ["Heavy", "Long", "Unplayed B", "Unplayed A"]),
    ];
    for (sort, order, expected) in cases {
        app.get(format!("/releases?sort={sort}&order={order}"))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("sort", sort)
            .equals("order", order)
            .satisfies("releases.data", move |releases: Vec<Value>| titles(&releases) == expected);
    }

    Ok(())
}

#[laravel::test]
async fn a_release_shows_its_tracklist(app: Application) -> laravel::Result<()> {
    scan().await?;
    let user = User::factory().create().await?;
    let release_id = recording_of("tone1.flac").await?.release_id;
    let release = Release::find_or_fail(release_id).await?;
    let release_uuid = release.uuid;

    app.get(format!("/releases/{release_uuid}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Releases/Show")
        .equals("release.id", release_uuid.to_string())
        .equals("release.cover_version", release.cover_version)
        .has("release.mediums.0.position")
        .has("recordings.0.medium_position")
        .has("recordings.0.credits")
        .has("recordings.0.duration_ms");

    Ok(())
}

#[laravel::test]
async fn an_unknown_release_is_not_found(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get(format!("/releases/{}", str::uuid())).acting_as(&user).await.assert_not_found();
    app.get("/releases/999").acting_as(&user).await.assert_not_found();

    Ok(())
}

async fn release_by(
    artists: &[&Artist],
    title: &str,
    release_type: Option<ReleaseType>,
    original_date: Option<&str>,
) -> laravel::Result<Release> {
    let release = create!(Release::factory() { title, release_type, original_date }).await?;
    let name = artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(" & ");
    let credit = create!(release.credits() { role: Role::AlbumArtist, name }).await?;
    credit_to(&credit, artists).await?;
    Ok(release)
}

async fn recording_on(release: &Release, role: Role, artists: &[&Artist]) -> laravel::Result<()> {
    let recording = create!(Recording::factory() { release }).await?;
    let name = artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(" & ");
    let credit = create!(recording.credits() { role, name }).await?;
    credit_to(&credit, artists).await
}

async fn credit_to(credit: &Credit, artists: &[&Artist]) -> laravel::Result<()> {
    for (position, artist) in (0_i64..).zip(artists) {
        credit.artists().attach((*artist, joined!(CreditArtist { position }))).await?;
    }
    Ok(())
}

fn titles(releases: &[Value]) -> Vec<&str> {
    releases.iter().map(|release| release["title"].as_str().unwrap_or_default()).collect()
}

async fn artist(name: &str) -> laravel::Result<Artist> {
    create!(Artist { uuid: Artist::uuid_for(name), name }).await
}

#[laravel::test]
async fn an_artist_shows_their_discography(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let daft_punk = artist("Daft Punk").await?;
    let pharrell = artist("Pharrell Williams").await?;
    let the_weeknd = artist("The Weeknd").await?;
    let composer = artist("Nile Rodgers").await?;
    release_by(&[&daft_punk], "Homework", Some(ReleaseType::Album), Some("1997-01-20")).await?;
    let discovery =
        release_by(&[&daft_punk], "Discovery", Some(ReleaseType::Album), Some("2001-03-12"))
            .await?;
    recording_on(&discovery, Role::Artist, &[&daft_punk]).await?;
    release_by(&[&daft_punk], "Daft Club", Some(ReleaseType::Other), None).await?;
    release_by(&[&daft_punk], "Alive 1997", None, Some("2001-10-01")).await?;
    release_by(
        &[&daft_punk, &pharrell],
        "Get Lucky",
        Some(ReleaseType::Single),
        Some("2013-04-19"),
    )
    .await?;
    let starboy =
        release_by(&[&the_weeknd], "Starboy", Some(ReleaseType::Album), Some("2016-11-25")).await?;
    recording_on(&starboy, Role::Artist, &[&the_weeknd, &daft_punk]).await?;
    recording_on(&starboy, Role::Composer, &[&composer]).await?;

    app.get(format!("/artists/{}", daft_punk.uuid))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Artists/Show")
        .equals("artist.id", daft_punk.uuid.to_string())
        .equals("artist.name", "Daft Punk")
        .has("discography.albums.0.cover_version")
        .satisfies("discography.albums", |releases: Vec<Value>| {
            titles(&releases) == ["Discovery", "Homework"]
        })
        .has_count("discography.eps", 0)
        .satisfies("discography.singles", |releases: Vec<Value>| titles(&releases) == ["Get Lucky"])
        .satisfies("discography.other", |releases: Vec<Value>| {
            titles(&releases) == ["Alive 1997", "Daft Club"]
        })
        .satisfies("discography.appears_on", |releases: Vec<Value>| {
            titles(&releases) == ["Starboy"]
        });
    app.get(format!("/artists/{}", pharrell.uuid))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .satisfies("discography.singles", |releases: Vec<Value>| titles(&releases) == ["Get Lucky"])
        .has_count("discography.appears_on", 0);
    app.get(format!("/artists/{}", composer.uuid))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("discography.albums", 0)
        .has_count("discography.appears_on", 0);

    Ok(())
}

#[laravel::test]
async fn an_unknown_artist_is_not_found(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get(format!("/artists/{}", str::uuid())).acting_as(&user).await.assert_not_found();
    app.get("/artists/999").acting_as(&user).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn opus_streams_as_ogg_opus(app: Application) -> laravel::Result<()> {
    scan().await?;
    let user = User::factory().create().await?;
    let recording = recording_of("tone1.opus").await?;

    app.get(format!("/recordings/{}/stream", recording.uuid))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_header("content-type", "audio/ogg; codecs=opus");

    Ok(())
}

#[laravel::test]
async fn a_missing_file_does_not_stream(app: Application) -> laravel::Result<()> {
    scan().await?;
    let user = User::factory().create().await?;
    let recording = recording_of("tone1.flac").await?;
    Recording::query()
        .filter(Recording::id.eq(recording.id))
        .update()
        .missing_since(laravel::now())
        .await?;

    app.get(format!("/recordings/{}/stream", recording.uuid))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_release_without_pictures_has_no_cover(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("covers")?;
    scan().await?;
    let user = User::factory().create().await?;
    let release_id = recording_of("tone1.flac").await?.release_id;
    let release = Release::find_or_fail(release_id).await?;

    app.get(format!("/releases/{}/cover?v=1", release.uuid))
        .acting_as(&user)
        .await
        .assert_not_found();

    app.get(format!("/releases/{}", release.uuid))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("release.cover_version", Value::Null)
        .missing("release.cover_hash");

    Ok(())
}

#[laravel::test]
async fn a_release_with_a_picture_serves_its_cached_cover(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("covers")?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("01.flac");
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/audio/tone1.flac"), &file)?;
    let mut png = Vec::new();
    DynamicImage::new_rgb8(600, 600).write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
    let mut tagged = lofty::read_from_path(&file)?;
    let tag_type = tagged.primary_tag_type();
    if tagged.tag(tag_type).is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged.tag_mut(tag_type).unwrap();
    tag.push(TagItem::new(ItemKey::AlbumTitle, ItemValue::Text("Abbey Road".into())));
    tag.push_picture(
        Picture::unchecked(png).pic_type(PictureType::CoverFront).mime_type(MimeType::Png).build(),
    );
    tagged.save_to_path(&file, WriteOptions::default())?;

    scanner::scan(FileSystem::new(dir.path().to_path_buf()), ScanMode::Incremental).await?;
    app.swap(CoverCache::new(dir.path().to_path_buf()));
    let release = Release::query().first().await?.expect("the release was scanned");
    let user = User::factory().create().await?;

    app.get(format!(
        "/releases/{}/cover?v={}",
        release.uuid,
        release.cover_version.expect("scanned release has a cover version")
    ))
    .acting_as(&user)
    .await
    .assert_ok()
    .assert_header("content-type", "image/jpeg")
    .assert_header_contains("cache-control", "private")
    .assert_header_contains("cache-control", "immutable");

    app.get(format!("/releases/{}", release.uuid))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("release.cover_version", release.cover_version)
        .missing("release.cover_hash");

    Ok(())
}

#[laravel::test]
async fn guests_get_nothing(app: Application) {
    let id = str::uuid();
    app.get(format!("/releases/{id}/cover")).await.assert_redirect_to("/sign-in");
    app.get(format!("/recordings/{id}/stream")).await.assert_redirect_to("/sign-in");
}

#[laravel::test]
async fn a_scan_fails_when_saving_fails(app: Application) -> laravel::Result<()> {
    let _ = &app;
    db::query!(
        "CREATE TRIGGER no_recordings BEFORE INSERT ON recordings BEGIN SELECT RAISE(ABORT, 'no recordings'); END"
    )
    .statement()
    .await?;

    let error = scan().await.expect_err("saving fails");

    assert!(format!("{error:#}").contains("failed to save the scan"), "{error:#}");
    let scan = LibraryScan::latest().await?.expect("a scan was recorded");
    assert_eq!(scan.status, ScanStatus::Failed);
    assert!(scan.error.is_some_and(|error| error.contains("no recordings")));
    let _queue = queue::fake();
    assert!(ScanLibrary::queue(ScanMode::Incremental).await?.is_some(), "the lock is released");

    Ok(())
}

#[laravel::test]
async fn a_failed_scan_start_releases_the_lock(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let _queue = queue::fake();
    db::query!(
        "CREATE TRIGGER no_scans BEFORE INSERT ON library_scans BEGIN SELECT RAISE(ABORT, 'no scans'); END"
    )
    .statement()
    .await?;

    let error = ScanLibrary::queue(ScanMode::Incremental).await.expect_err("recording scan fails");
    assert!(format!("{error:#}").contains("no scans"), "{error:#}");

    db::query!("DROP TRIGGER no_scans").statement().await?;
    assert!(ScanLibrary::queue(ScanMode::Incremental).await?.is_some(), "the lock is released");

    Ok(())
}
