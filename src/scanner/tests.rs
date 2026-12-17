use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use laravel::Application;
use laravel::db::{self, AssertSqlSafe, Condition, Json};
use laravel::model::Relation;
use laravel::str::Uuid;
use laravel::time::{SignedDuration, Timestamp};
use lofty::tag::{ItemKey, ItemValue, TagItem};
use serde_json::{Value, json};
use strum::IntoEnumIterator;
use tempfile::TempDir;

use crate::audio::Format;
use crate::models::{Artist, Credit, Recording, Release, Role};
use crate::scanner::scan::{FoundFile, Source};
use crate::scanner::stored_files::Fingerprint;
use crate::scanner::{self, Failure, FileSystem, ScanMode};
use crate::tag::{self, Metadata, Tags};

const ABBEY_ROAD: [(ItemKey, &str); 2] =
    [(ItemKey::AlbumTitle, "Abbey Road"), (ItemKey::AlbumArtist, "The Beatles")];

/// GIVEN: one directory with tracks from two different albums by the same
/// artist, Abbey Road and Let It Be, each consistently tagged. No
/// MusicBrainz ids or barcodes to match on.
///
/// EXPECTED: two separate releases, one per album. Sharing a directory doesn't
/// pool files whose tags belong to different releases.
#[laravel::test(app = crate::testing::create)]
async fn two_albums_in_one_directory(_app: Application) {
    let mut library = Library::new().await;
    for (path, title, album, date) in [
        ("Downloads/01 Come Together", "Come Together", "Abbey Road", "1969-09-26"),
        ("Downloads/02 Something", "Something", "Abbey Road", "1969-09-26"),
        ("Downloads/01 Two of Us", "Two of Us", "Let It Be", "1970-05-08"),
        ("Downloads/06 Let It Be", "Let It Be", "Let It Be", "1970-05-08"),
    ] {
        library.add(
            path,
            &[
                (ItemKey::AlbumTitle, album),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackArtist, "The Beatles"),
                (ItemKey::ReleaseDate, date),
                (ItemKey::TrackTitle, title),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            ["Downloads/01 Come Together", "Downloads/02 Something"],
            ["Downloads/01 Two of Us", "Downloads/06 Let It Be"],
        ],
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist", "date"]).await,
        [
            json!({
                "title": "Abbey Road",
                "albumartist": solo("The Beatles"),
                "date": "1969-09-26",
            }),
            json!({
                "title": "Let It Be",
                "albumartist": solo("The Beatles"),
                "date": "1970-05-08",
            }),
        ],
    );
}

/// GIVEN: Abbey Road, scanned once. Then one file is renamed within its
/// directory. Its tags and audio stay the same.
///
/// EXPECTED: after the rescan, the renamed file is still the same recording,
/// now with the new path, and the release is still the same release.
#[laravel::test(app = crate::testing::create)]
async fn rename_file(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/track02", "tone2", "Something");
    library.scan().await;
    let before = library.ids().await;

    library.move_file("The Beatles/Abbey Road/track02", "The Beatles/Abbey Road/02 Something");
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"]],
    );
    assert_eq!(
        after["The Beatles/Abbey Road/01 Come Together"],
        before["The Beatles/Abbey Road/01 Come Together"],
    );
    assert_eq!(
        after["The Beatles/Abbey Road/02 Something"],
        before["The Beatles/Abbey Road/track02"],
    );
}

fn add_abbey_road_track(library: &mut Library, path: &str, audio: &str, title: &str) {
    library.add_audio(path, audio, &[&ABBEY_ROAD[..], &[(ItemKey::TrackTitle, title)]].concat());
}

/// GIVEN: an album with no album_artist tag, only a track artist.
///
/// EXPECTED: the release's album artist credit falls back to the most common
/// track artist.
#[laravel::test(app = crate::testing::create)]
async fn album_artist_fallback(_app: Application) {
    let dark_side =
        [(ItemKey::AlbumTitle, "The Dark Side of the Moon"), (ItemKey::TrackArtist, "Pink Floyd")];

    let mut library = Library::new().await;
    library.add(
        "Pink Floyd/The Dark Side of the Moon/01 Speak to Me",
        &[&dark_side[..], &[(ItemKey::TrackTitle, "Speak to Me")]].concat(),
    );
    library.add(
        "Pink Floyd/The Dark Side of the Moon/02 Breathe",
        &[&dark_side[..], &[(ItemKey::TrackTitle, "Breathe")]].concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [[
            "Pink Floyd/The Dark Side of the Moon/01 Speak to Me",
            "Pink Floyd/The Dark Side of the Moon/02 Breathe",
        ]]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": "The Dark Side of the Moon", "albumartist": solo("Pink Floyd") })]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [
            json!({ "title": "Speak to Me", "artist": solo("Pink Floyd") }),
            json!({ "title": "Breathe", "artist": solo("Pink Floyd") }),
        ]
    );
}

/// GIVEN: an album without an album artist tag, where some tracks credit a
/// featured artist. Each track has an artists list, as Picard writes it.
///
/// EXPECTED: one release per artist text. The artist tag is taken as is, and
/// the artists list doesn't hold tracks together. Fixing this is up to the
/// user, by tagging an album artist. Each credit has the artists of the
/// artists list, and each release takes the credit of its tracks as its album
/// artist.
#[laravel::test(app = crate::testing::create)]
async fn featured_artists_without_album_artist(_app: Application) {
    let supernatural = [
        (ItemKey::AlbumTitle, "Supernatural"),
        (ItemKey::Genre, "Rock"),
        (ItemKey::Label, "Arista Records"),
        (ItemKey::MusicBrainzReleaseType, "album"),
        (ItemKey::ReleaseDate, "1999-06-15"),
    ];

    let mut library = Library::new().await;
    library.add(
        "Santana/Supernatural/01 (Da Le) Yaleo",
        &[
            &supernatural[..],
            &[
                (ItemKey::TrackTitle, "(Da Le) Yaleo"),
                (ItemKey::TrackArtist, "Santana"),
                (ItemKey::TrackArtists, "Santana"),
            ],
        ]
        .concat(),
    );
    library.add(
        "Santana/Supernatural/04 Africa Bamba",
        &[
            &supernatural[..],
            &[
                (ItemKey::TrackTitle, "Africa Bamba"),
                (ItemKey::TrackArtist, "Santana"),
                (ItemKey::TrackArtists, "Santana"),
            ],
        ]
        .concat(),
    );
    library.add(
        "Santana/Supernatural/05 Smooth",
        &[
            &supernatural[..],
            &[
                (ItemKey::TrackTitle, "Smooth"),
                (ItemKey::TrackArtist, "Santana feat. Rob Thomas"),
                (ItemKey::TrackArtists, "Santana"),
                (ItemKey::TrackArtists, "Rob Thomas"),
            ],
        ]
        .concat(),
    );
    library.add(
        "Santana/Supernatural/07 Maria Maria",
        &[
            &supernatural[..],
            &[
                (ItemKey::TrackTitle, "Maria Maria"),
                (ItemKey::TrackArtist, "Santana feat. The Product G&B"),
                (ItemKey::TrackArtists, "Santana"),
                (ItemKey::TrackArtists, "The Product G&B"),
            ],
        ]
        .concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            &["Santana/Supernatural/01 (Da Le) Yaleo", "Santana/Supernatural/04 Africa Bamba"][..],
            &["Santana/Supernatural/05 Smooth"],
            &["Santana/Supernatural/07 Maria Maria"],
        ]
    );
    let rob_thomas = credit("Santana feat. Rob Thomas", &["Santana", "Rob Thomas"]);
    let the_product = credit("Santana feat. The Product G&B", &["Santana", "The Product G&B"]);
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [
            json!({ "title": "Supernatural", "albumartist": solo("Santana") }),
            json!({ "title": "Supernatural", "albumartist": rob_thomas.clone() }),
            json!({ "title": "Supernatural", "albumartist": the_product.clone() }),
        ]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [
            json!({ "title": "(Da Le) Yaleo", "artist": solo("Santana") }),
            json!({ "title": "Africa Bamba", "artist": solo("Santana") }),
            json!({ "title": "Smooth", "artist": rob_thomas }),
            json!({ "title": "Maria Maria", "artist": the_product }),
        ]
    );
}

/// GIVEN: an album where some tracks have no album artist tag. One of them
/// has the album's artist as its track artist, the other credits a featured
/// artist.
///
/// EXPECTED: a track without an album artist uses its artist text instead, so
/// it joins only if that matches. The featured artist splits it off; fixing
/// this is up to the user, by tagging an album artist. The file names don't
/// change the result, so it is the same whether Smooth comes before or after
/// Africa Bamba.
#[laravel::test(app = crate::testing::create)]
async fn album_artist_missing(_app: Application) {
    let supernatural = [
        (ItemKey::AlbumTitle, "Supernatural"),
        (ItemKey::Genre, "Rock"),
        (ItemKey::Label, "Arista Records"),
        (ItemKey::MusicBrainzReleaseType, "album"),
        (ItemKey::ReleaseDate, "1999-06-15"),
    ];

    for smooth in ["Santana/Supernatural/05 Smooth", "Santana/Supernatural/03 Smooth"] {
        let mut library = Library::new().await;
        library.add(
            "Santana/Supernatural/01 (Da Le) Yaleo",
            &[
                &supernatural[..],
                &[
                    (ItemKey::TrackTitle, "(Da Le) Yaleo"),
                    (ItemKey::AlbumArtist, "Santana"),
                    (ItemKey::TrackArtist, "Santana"),
                ],
            ]
            .concat(),
        );
        library.add(
            "Santana/Supernatural/04 Africa Bamba",
            &[
                &supernatural[..],
                &[(ItemKey::TrackTitle, "Africa Bamba"), (ItemKey::TrackArtist, "Santana")],
            ]
            .concat(),
        );
        library.add(
            smooth,
            &[
                &supernatural[..],
                &[
                    (ItemKey::TrackTitle, "Smooth"),
                    (ItemKey::TrackArtist, "Santana feat. Rob Thomas"),
                ],
            ]
            .concat(),
        );

        library.scan().await;

        assert_eq!(
            library.releases().await,
            [
                &["Santana/Supernatural/01 (Da Le) Yaleo", "Santana/Supernatural/04 Africa Bamba"]
                    [..],
                &[smooth],
            ],
            "{smooth}"
        );
        assert_eq!(
            library.release_fields(&["title", "albumartist"]).await,
            [
                json!({ "title": "Supernatural", "albumartist": solo("Santana") }),
                json!({ "title": "Supernatural", "albumartist": solo("Santana feat. Rob Thomas") }),
            ],
            "{smooth}"
        );
        let mut recordings = library.recording_fields(&["title", "artist"]).await;
        recordings.sort_by_key(|recording| recording["title"].to_string());
        assert_eq!(
            recordings,
            [
                json!({ "title": "(Da Le) Yaleo", "artist": solo("Santana") }),
                json!({ "title": "Africa Bamba", "artist": solo("Santana") }),
                json!({ "title": "Smooth", "artist": solo("Santana feat. Rob Thomas") }),
            ],
            "{smooth}"
        );
    }
}

/// GIVEN: an album where every track has the same album artist, and some
/// tracks credit a featured artist in their artist tag with "feat.". No
/// artists tag.
///
/// EXPECTED: one release, since the album artist is the same. The artist tag
/// is never split: only the artists tag lists separate artists. So each
/// artist credit is one artist, its whole text.
#[laravel::test(app = crate::testing::create)]
async fn featured_artists(_app: Application) {
    let supernatural = [
        (ItemKey::AlbumTitle, "Supernatural"),
        (ItemKey::AlbumArtist, "Santana"),
        (ItemKey::Genre, "Rock"),
        (ItemKey::Label, "Arista Records"),
        (ItemKey::MusicBrainzReleaseType, "album"),
        (ItemKey::ReleaseDate, "1999-06-15"),
    ];

    let mut library = Library::new().await;
    library.add(
        "Santana/Supernatural/01 (Da Le) Yaleo",
        &[
            &supernatural[..],
            &[(ItemKey::TrackTitle, "(Da Le) Yaleo"), (ItemKey::TrackArtist, "Santana")],
        ]
        .concat(),
    );
    library.add(
        "Santana/Supernatural/05 Smooth",
        &[
            &supernatural[..],
            &[(ItemKey::TrackTitle, "Smooth"), (ItemKey::TrackArtist, "Santana feat. Rob Thomas")],
        ]
        .concat(),
    );
    library.add(
        "Santana/Supernatural/07 Maria Maria",
        &[
            &supernatural[..],
            &[
                (ItemKey::TrackTitle, "Maria Maria"),
                (ItemKey::TrackArtist, "Santana feat. The Product G&B"),
            ],
        ]
        .concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [[
            "Santana/Supernatural/01 (Da Le) Yaleo",
            "Santana/Supernatural/05 Smooth",
            "Santana/Supernatural/07 Maria Maria",
        ]]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": "Supernatural", "albumartist": solo("Santana") })]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [
            json!({ "title": "(Da Le) Yaleo", "artist": solo("Santana") }),
            json!({ "title": "Smooth", "artist": solo("Santana feat. Rob Thomas") }),
            json!({ "title": "Maria Maria", "artist": solo("Santana feat. The Product G&B") }),
        ]
    );
}

/// GIVEN: a compilation where every track has "Various Artists" as album
/// artist, as Picard writes it, and its own track artist.
///
/// EXPECTED: one release credited to Various Artists, as tagged, and each
/// recording keeps its own track artist.
#[laravel::test(app = crate::testing::create)]
async fn various_artists_compilation(_app: Application) {
    let mut library = Library::new().await;
    add_sixties_gold(
        &mut library,
        &[(ItemKey::AlbumTitle, "Sixties Gold"), (ItemKey::AlbumArtist, "Various Artists")],
    );

    library.scan().await;

    assert_sixties_gold(&library, solo("Various Artists")).await;
}

/// GIVEN: a compilation without album artist tags or compilation flags, where
/// each track has its own artist and all of them share a MusicBrainz album id.
///
/// EXPECTED: one release, since a shared MusicBrainz album id holds tracks
/// together whatever their artists. Without an album artist or a
/// compilation flag, its album artist is the most common track artist, on a
/// tie the first, and each recording keeps its own track artist.
#[laravel::test(app = crate::testing::create)]
async fn compilation_without_album_artist(_app: Application) {
    let mut library = Library::new().await;
    add_sixties_gold(
        &mut library,
        &[
            (ItemKey::AlbumTitle, "Sixties Gold"),
            (ItemKey::MusicBrainzReleaseId, "4c2a8e1f-7b3d-4e6a-9f10-2d5b8c7e1a01"),
        ],
    );

    library.scan().await;

    assert_sixties_gold(&library, solo("Dusty Springfield")).await;
}

/// GIVEN: a compilation without album artist tags or MusicBrainz ids, as
/// iTunes writes it: every track has the compilation flag set and its own
/// track artist.
///
/// EXPECTED: one release, since the compilation flag holds tracks together
/// whatever their artists. It has no album artist, since no file names one
/// and the scanner doesn't make one up, and each recording keeps its own
/// track artist.
#[laravel::test(app = crate::testing::create)]
async fn compilation_flag_without_album_artist(_app: Application) {
    let mut library = Library::new().await;
    add_sixties_gold(
        &mut library,
        &[(ItemKey::AlbumTitle, "Sixties Gold"), (ItemKey::FlagCompilation, "1")],
    );

    library.scan().await;

    assert_sixties_gold(&library, Value::Null).await;
}

fn add_sixties_gold(library: &mut Library, album_tags: &[(ItemKey, &str)]) {
    library.add(
        "Various Artists/Sixties Gold/01 Son of a Preacher Man",
        &[
            album_tags,
            &[
                (ItemKey::TrackTitle, "Son of a Preacher Man"),
                (ItemKey::TrackArtist, "Dusty Springfield"),
            ],
        ]
        .concat(),
    );
    library.add(
        "Various Artists/Sixties Gold/02 Sunny Afternoon",
        &[
            album_tags,
            &[(ItemKey::TrackTitle, "Sunny Afternoon"), (ItemKey::TrackArtist, "The Kinks")],
        ]
        .concat(),
    );
    library.add(
        "Various Artists/Sixties Gold/03 Mrs. Robinson",
        &[
            album_tags,
            &[(ItemKey::TrackTitle, "Mrs. Robinson"), (ItemKey::TrackArtist, "Simon & Garfunkel")],
        ]
        .concat(),
    );
}

async fn assert_sixties_gold(library: &Library, album_artist: Value) {
    assert_eq!(
        library.releases().await,
        [[
            "Various Artists/Sixties Gold/01 Son of a Preacher Man",
            "Various Artists/Sixties Gold/02 Sunny Afternoon",
            "Various Artists/Sixties Gold/03 Mrs. Robinson",
        ]]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": "Sixties Gold", "albumartist": album_artist })]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [
            json!({ "title": "Son of a Preacher Man", "artist": solo("Dusty Springfield") }),
            json!({ "title": "Sunny Afternoon", "artist": solo("The Kinks") }),
            json!({ "title": "Mrs. Robinson", "artist": solo("Simon & Garfunkel") }),
        ]
    );
}

/// GIVEN: a joint album by two artists, tagged the way Picard writes it: a
/// single album artist with the joined credit, and an album artists tag with
/// each artist as a separate value. The same goes for the track artists.
///
/// EXPECTED: one release, credited to the joined text with each album
/// artist as a separate artist, as tagged, and " & " between them as the
/// first one's join phrase. The recordings are credited the same way.
#[laravel::test(app = crate::testing::create)]
async fn multiple_album_artists(_app: Application) {
    let watch_the_throne = [
        (ItemKey::AlbumTitle, "Watch the Throne"),
        (ItemKey::AlbumArtist, "JAY-Z & Kanye West"),
        (ItemKey::AlbumArtists, "JAY-Z"),
        (ItemKey::AlbumArtists, "Kanye West"),
        (ItemKey::TrackArtist, "JAY-Z & Kanye West"),
        (ItemKey::TrackArtists, "JAY-Z"),
        (ItemKey::TrackArtists, "Kanye West"),
    ];

    let mut library = Library::new().await;
    library.add(
        "JAY-Z & Kanye West/Watch the Throne/01 No Church in the Wild",
        &[&watch_the_throne[..], &[(ItemKey::TrackTitle, "No Church in the Wild")]].concat(),
    );
    library.add(
        "JAY-Z & Kanye West/Watch the Throne/02 Lift Off",
        &[&watch_the_throne[..], &[(ItemKey::TrackTitle, "Lift Off")]].concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [[
            "JAY-Z & Kanye West/Watch the Throne/01 No Church in the Wild",
            "JAY-Z & Kanye West/Watch the Throne/02 Lift Off",
        ]]
    );
    let jay_z_and_kanye_west = credit("JAY-Z & Kanye West", &["JAY-Z", "Kanye West"]);
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": "Watch the Throne", "albumartist": jay_z_and_kanye_west.clone() })]
    );
    assert_eq!(
        library
            .query(
                "SELECT json_object('name', name, 'join_phrases', json((
                     SELECT json_group_array(join_phrase ORDER BY position)
                     FROM credit_artists WHERE credit_id = credits.id
                 )))
                 FROM credits WHERE role = 'albumartist'",
            )
            .await,
        [json!({ "name": "JAY-Z & Kanye West", "join_phrases": [" & ", ""] })]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [
            json!({ "title": "No Church in the Wild", "artist": jay_z_and_kanye_west.clone() }),
            json!({ "title": "Lift Off", "artist": jay_z_and_kanye_west }),
        ]
    );
}

/// GIVEN: two albums with the same title, "Greatest Hits", by different album
/// artists: Queen and ABBA. No release dates, labels, MusicBrainz ids or
/// barcodes to tell them apart.
///
/// EXPECTED: two separate releases, one per album artist.
#[laravel::test(app = crate::testing::create)]
async fn different_album_artists(_app: Application) {
    let mut library = Library::new().await;
    for (path, title, artist) in [
        ("Queen/Greatest Hits/01 Bohemian Rhapsody", "Bohemian Rhapsody", "Queen"),
        (
            "Queen/Greatest Hits/02 Another One Bites the Dust",
            "Another One Bites the Dust",
            "Queen",
        ),
        ("ABBA/Greatest Hits/01 SOS", "SOS", "ABBA"),
        ("ABBA/Greatest Hits/02 He Is Your Brother", "He Is Your Brother", "ABBA"),
    ] {
        library.add(
            path,
            &[
                (ItemKey::AlbumTitle, "Greatest Hits"),
                (ItemKey::AlbumArtist, artist),
                (ItemKey::TrackArtist, artist),
                (ItemKey::TrackTitle, title),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            ["ABBA/Greatest Hits/01 SOS", "ABBA/Greatest Hits/02 He Is Your Brother"],
            [
                "Queen/Greatest Hits/01 Bohemian Rhapsody",
                "Queen/Greatest Hits/02 Another One Bites the Dust",
            ],
        ]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [
            json!({ "title": "Greatest Hits", "albumartist": solo("ABBA") }),
            json!({ "title": "Greatest Hits", "albumartist": solo("Queen") }),
        ]
    );
}

/// GIVEN: Homogenic, where the album artist "Björk" is written in two Unicode
/// normalization forms: composed (NFC, "ö" as one code point) and decomposed
/// (NFD, "o" followed by a combining diaeresis, as macOS often writes it).
/// They look identical but differ byte for byte. No MusicBrainz ids or
/// barcodes to match on.
///
/// EXPECTED: one release, since both forms are the same text. Tag values are
/// normalized to NFC, so the release and both recordings have the composed
/// form.
#[laravel::test(app = crate::testing::create)]
async fn album_artists_differ_in_unicode_normalization(_app: Application) {
    const COMPOSED: &str = "Bj\u{f6}rk";
    const DECOMPOSED: &str = "Bjo\u{308}rk";

    let mut library = Library::new().await;
    library.add(
        "Björk/Homogenic/01 Hunter",
        &[
            (ItemKey::AlbumTitle, "Homogenic"),
            (ItemKey::AlbumArtist, COMPOSED),
            (ItemKey::TrackArtist, COMPOSED),
            (ItemKey::TrackTitle, "Hunter"),
        ],
    );
    library.add(
        "Björk/Homogenic/02 Jóga",
        &[
            (ItemKey::AlbumTitle, "Homogenic"),
            (ItemKey::AlbumArtist, DECOMPOSED),
            (ItemKey::TrackArtist, DECOMPOSED),
            (ItemKey::TrackTitle, "Jóga"),
        ],
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [["Björk/Homogenic/01 Hunter", "Björk/Homogenic/02 Jóga"]]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": "Homogenic", "albumartist": solo(COMPOSED) })]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [
            json!({ "title": "Hunter", "artist": solo(COMPOSED) }),
            json!({ "title": "Jóga", "artist": solo(COMPOSED) }),
        ]
    );
}

/// GIVEN: a directory of files without any tags.
///
/// EXPECTED: one release, since untagged files in the same directory have
/// nothing but their directory to go by. It has no album and no album
/// artist, and the recordings have no artist, since the scanner doesn't make
/// them up.
#[laravel::test(app = crate::testing::create)]
async fn no_tags(_app: Application) {
    let mut library = Library::new().await;
    library.add("Unsorted/track01", &[]);
    library.add("Unsorted/track02", &[]);

    library.scan().await;

    assert_eq!(library.releases().await, [["Unsorted/track01", "Unsorted/track02"]]);
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": null, "albumartist": null })]
    );
    assert_eq!(
        library.recording_fields(&["title", "artist"]).await,
        [json!({ "title": null, "artist": null }), json!({ "title": null, "artist": null })]
    );
}

/// GIVEN: two directories of files without any tags.
///
/// EXPECTED: two separate releases, one per directory, both without album and
/// album artist. Untagged files only go together with untagged files in the
/// same directory: two missing albums aren't the same album.
#[laravel::test(app = crate::testing::create)]
async fn no_tags_different_directories(_app: Application) {
    let mut library = Library::new().await;
    library.add("Unsorted/A/track01", &[]);
    library.add("Unsorted/A/track02", &[]);
    library.add("Unsorted/B/track01", &[]);
    library.add("Unsorted/B/track02", &[]);

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            ["Unsorted/A/track01", "Unsorted/A/track02"],
            ["Unsorted/B/track01", "Unsorted/B/track02"],
        ]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [
            json!({ "title": null, "albumartist": null }),
            json!({ "title": null, "albumartist": null }),
        ]
    );
}

/// GIVEN: one directory where some files are tagged as Abbey Road and the
/// others have no tags at all.
///
/// EXPECTED: two separate releases. The tagged files form Abbey Road, and the
/// untagged files form a release without album and album artist. Sharing a
/// directory doesn't make the untagged files join Abbey Road: the album is
/// the one tag a file needs to join a release that has one.
#[laravel::test(app = crate::testing::create)]
async fn partially_tagged_directory(_app: Application) {
    let abbey_road = [
        (ItemKey::AlbumTitle, "Abbey Road"),
        (ItemKey::AlbumArtist, "The Beatles"),
        (ItemKey::TrackArtist, "The Beatles"),
        (ItemKey::ReleaseDate, "1969-09-26"),
    ];

    let mut library = Library::new().await;
    library.add(
        "The Beatles/Abbey Road/01 Come Together",
        &[&abbey_road[..], &[(ItemKey::TrackTitle, "Come Together")]].concat(),
    );
    library.add(
        "The Beatles/Abbey Road/02 Something",
        &[&abbey_road[..], &[(ItemKey::TrackTitle, "Something")]].concat(),
    );
    library.add("The Beatles/Abbey Road/track03", &[]);
    library.add("The Beatles/Abbey Road/track04", &[]);

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            ["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"],
            ["The Beatles/Abbey Road/track03", "The Beatles/Abbey Road/track04"],
        ]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist", "date"]).await,
        [
            json!({
                "title": "Abbey Road",
                "albumartist": solo("The Beatles"),
                "date": "1969-09-26",
            }),
            json!({ "title": null, "albumartist": null, "date": null }),
        ]
    );
}

/// GIVEN: Abbey Road, fully and consistently tagged, but with the files split
/// across two directories: most of the album is in the library, and one
/// track ended up in a separate downloads directory.
///
/// EXPECTED: one release, since directories play no part for tagged files.
#[laravel::test(app = crate::testing::create)]
async fn split_across_directories(_app: Application) {
    let abbey_road = [
        (ItemKey::AlbumTitle, "Abbey Road"),
        (ItemKey::AlbumArtist, "The Beatles"),
        (ItemKey::TrackArtist, "The Beatles"),
        (ItemKey::Barcode, "094638246824"),
        (ItemKey::ReleaseDate, "1969-09-26"),
        (ItemKey::MusicBrainzReleaseId, "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7"),
    ];

    let mut library = Library::new().await;
    add_split_abbey_road(&mut library, &abbey_road);

    library.scan().await;

    assert_split_abbey_road(&library).await;
}

/// GIVEN: Abbey Road tagged with only album, album artist and release date,
/// and with the files split across two directories: most of the album is in
/// the library, and one track ended up in a separate downloads directory. No
/// MusicBrainz ids or barcodes to match on.
///
/// EXPECTED: one release, since album, album artist and release date match
/// and nothing conflicts, and directories play no part for tagged files.
#[laravel::test(app = crate::testing::create)]
async fn split_across_directories_weak_match(_app: Application) {
    let abbey_road = [
        (ItemKey::AlbumTitle, "Abbey Road"),
        (ItemKey::AlbumArtist, "The Beatles"),
        (ItemKey::TrackArtist, "The Beatles"),
        (ItemKey::ReleaseDate, "1969-09-26"),
    ];

    let mut library = Library::new().await;
    add_split_abbey_road(&mut library, &abbey_road);

    library.scan().await;

    assert_split_abbey_road(&library).await;
}

fn add_split_abbey_road(library: &mut Library, album_tags: &[(ItemKey, &str)]) {
    library.add(
        "The Beatles/Abbey Road/01 Come Together",
        &[album_tags, &[(ItemKey::TrackTitle, "Come Together")]].concat(),
    );
    library.add(
        "The Beatles/Abbey Road/02 Something",
        &[album_tags, &[(ItemKey::TrackTitle, "Something")]].concat(),
    );
    library
        .add("Downloads/16 The End", &[album_tags, &[(ItemKey::TrackTitle, "The End")]].concat());
}

async fn assert_split_abbey_road(library: &Library) {
    assert_eq!(
        library.releases().await,
        [[
            "Downloads/16 The End",
            "The Beatles/Abbey Road/01 Come Together",
            "The Beatles/Abbey Road/02 Something",
        ]]
    );
    assert_eq!(
        library.release_fields(&["title", "albumartist"]).await,
        [json!({ "title": "Abbey Road", "albumartist": solo("The Beatles") })]
    );
}

/// GIVEN: Abbey Road, consistently tagged, but only some of the tracks have a
/// MusicBrainz album id, since only they were retagged with Picard.
///
/// EXPECTED: one release. A missing MusicBrainz album id doesn't contradict
/// the tracks that have one, so the track without it still joins, and the
/// release takes the id from the tracks that have it.
#[laravel::test(app = crate::testing::create)]
async fn musicbrainz_album_id_on_some_tracks(_app: Application) {
    let abbey_road = [
        (ItemKey::AlbumTitle, "Abbey Road"),
        (ItemKey::AlbumArtist, "The Beatles"),
        (ItemKey::TrackArtist, "The Beatles"),
        (ItemKey::ReleaseDate, "1969-09-26"),
    ];
    let musicbrainz_album_id =
        (ItemKey::MusicBrainzReleaseId, "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7");

    let mut library = Library::new().await;
    library.add(
        "The Beatles/Abbey Road/01 Come Together",
        &[&abbey_road[..], &[(ItemKey::TrackTitle, "Come Together"), musicbrainz_album_id]]
            .concat(),
    );
    library.add(
        "The Beatles/Abbey Road/02 Something",
        &[&abbey_road[..], &[(ItemKey::TrackTitle, "Something"), musicbrainz_album_id]].concat(),
    );
    library.add(
        "The Beatles/Abbey Road/16 The End",
        &[&abbey_road[..], &[(ItemKey::TrackTitle, "The End")]].concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [[
            "The Beatles/Abbey Road/01 Come Together",
            "The Beatles/Abbey Road/02 Something",
            "The Beatles/Abbey Road/16 The End",
        ]]
    );
    assert_eq!(
        library.release_fields(&["title", "musicbrainz_id"]).await,
        [json!({
            "title": "Abbey Road",
            "musicbrainz_id": "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7",
        })]
    );
}

/// GIVEN: two copies of Abbey Road with the same album, album artist, release
/// date and barcode, but different MusicBrainz album ids: the UK and the US
/// pressing of the same edition.
///
/// EXPECTED: two separate releases, one per MusicBrainz album id.
#[laravel::test(app = crate::testing::create)]
async fn different_musicbrainz_album_ids(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_pressings(&mut library);

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            [
                "The Beatles/Abbey Road (UK)/01 Come Together",
                "The Beatles/Abbey Road (UK)/02 Something"
            ],
            [
                "The Beatles/Abbey Road (US)/01 Come Together",
                "The Beatles/Abbey Road (US)/02 Something"
            ],
        ]
    );
    assert_eq!(
        library.release_fields(&["title", "musicbrainz_id"]).await,
        [
            json!({
                "title": "Abbey Road",
                "musicbrainz_id": "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7",
            }),
            json!({
                "title": "Abbey Road",
                "musicbrainz_id": "3f6c2d8a-71b4-4e09-a5d2-c8e1f04b7a63",
            }),
        ]
    );
}

/// GIVEN: the UK and the US pressing of Abbey Road, told apart only by their
/// MusicBrainz album ids, and a third copy of Come Together without one but
/// otherwise tagged like both.
///
/// EXPECTED: three releases. The track without an id fits both pressings, and
/// nothing in its tags says which, so it joins neither instead of the scanner
/// guessing. Fixing this is up to the user, by tagging the id.
#[laravel::test(app = crate::testing::create)]
async fn musicbrainz_album_id_missing_ambiguous(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_pressings(&mut library);
    library.add(
        "Downloads/01 Come Together",
        &[&ABBEY_ROAD_PRESSING[..], &[(ItemKey::TrackTitle, "Come Together")]].concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            &["Downloads/01 Come Together"][..],
            &[
                "The Beatles/Abbey Road (UK)/01 Come Together",
                "The Beatles/Abbey Road (UK)/02 Something"
            ],
            &[
                "The Beatles/Abbey Road (US)/01 Come Together",
                "The Beatles/Abbey Road (US)/02 Something"
            ],
        ]
    );
}

const ABBEY_ROAD_PRESSING: [(ItemKey, &str); 5] = [
    (ItemKey::AlbumTitle, "Abbey Road"),
    (ItemKey::AlbumArtist, "The Beatles"),
    (ItemKey::TrackArtist, "The Beatles"),
    (ItemKey::Barcode, "094638246824"),
    (ItemKey::ReleaseDate, "1969-09-26"),
];

fn add_abbey_road_pressings(library: &mut Library) {
    for (pressing, musicbrainz_album_id) in [
        ("UK", "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7"),
        ("US", "3f6c2d8a-71b4-4e09-a5d2-c8e1f04b7a63"),
    ] {
        for (file_name, title) in
            [("01 Come Together", "Come Together"), ("02 Something", "Something")]
        {
            library.add(
                &format!("The Beatles/Abbey Road ({pressing})/{file_name}"),
                &[
                    &ABBEY_ROAD_PRESSING[..],
                    &[
                        (ItemKey::TrackTitle, title),
                        (ItemKey::MusicBrainzReleaseId, musicbrainz_album_id),
                    ],
                ]
                .concat(),
            );
        }
    }
}

/// GIVEN: Abbey Road, consistently tagged with the same MusicBrainz album id,
/// but one track has a typo in its album title ("Abby Road"). A different
/// album title would normally split the release.
///
/// EXPECTED: one release, since the shared MusicBrainz album id outweighs the
/// different album title. The release takes the album title most tracks
/// agree on.
#[laravel::test(app = crate::testing::create)]
async fn same_musicbrainz_album_id_different_album_titles(_app: Application) {
    let mut library = Library::new().await;
    for (path, title, album) in [
        ("The Beatles/Abbey Road/01 Come Together", "Come Together", "Abbey Road"),
        ("The Beatles/Abbey Road/02 Something", "Something", "Abbey Road"),
        ("The Beatles/Abbey Road/16 The End", "The End", "Abby Road"),
    ] {
        library.add(
            path,
            &[
                (ItemKey::AlbumTitle, album),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::MusicBrainzReleaseId, "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7"),
                (ItemKey::TrackTitle, title),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [[
            "The Beatles/Abbey Road/01 Come Together",
            "The Beatles/Abbey Road/02 Something",
            "The Beatles/Abbey Road/16 The End",
        ]]
    );
    assert_eq!(library.release_fields(&["title"]).await, [json!({ "title": "Abbey Road" })]);
}

/// GIVEN: two tracks with the same MusicBrainz album id but different album
/// titles, one each, so neither title has a majority. Track 1 has the typo
/// "Abby Road", which sorts after "Abbey Road".
///
/// EXPECTED: one release, titled after the track with the lowest track
/// number. The file names don't change the result.
#[laravel::test(app = crate::testing::create)]
async fn album_title_tie_goes_to_lowest_track(_app: Application) {
    for (typo_path, other_path) in [("a", "b"), ("b", "a")] {
        let mut library = Library::new().await;
        library.add(
            &format!("Abbey Road/{typo_path}"),
            &[
                (ItemKey::AlbumTitle, "Abby Road"),
                (ItemKey::MusicBrainzReleaseId, "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7"),
                (ItemKey::TrackNumber, "1"),
            ],
        );
        library.add(
            &format!("Abbey Road/{other_path}"),
            &[
                (ItemKey::AlbumTitle, "Abbey Road"),
                (ItemKey::MusicBrainzReleaseId, "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7"),
                (ItemKey::TrackNumber, "2"),
            ],
        );

        library.scan().await;

        assert_eq!(library.releases().await, [["Abbey Road/a", "Abbey Road/b"]], "{typo_path}");
        assert_eq!(
            library.release_fields(&["title"]).await,
            [json!({ "title": "Abby Road" })],
            "{typo_path}"
        );
    }
}

/// GIVEN: two copies of Abbey Road with the same album and album artist, but
/// different barcodes: the 1987 CD and the 2009 remaster. No MusicBrainz ids
/// to tell them apart.
///
/// EXPECTED: two separate releases, one per barcode.
#[laravel::test(app = crate::testing::create)]
async fn different_barcodes(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::Barcode,
        "barcode",
        &[
            ("1987 CD", "077774644624", json!("077774644624")),
            ("2009 Remaster", "094638246824", json!("094638246824")),
        ],
    )
    .await;
}

/// GIVEN: two copies of Abbey Road with the same album and album artist, but
/// different catalog numbers: the UK LP (PCS 7088) and the US LP (SO-383).
/// No release dates, MusicBrainz ids or barcodes to tell them apart.
///
/// EXPECTED: two separate releases, one per catalog number.
#[laravel::test(app = crate::testing::create)]
async fn different_catalog_numbers(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::CatalogNumber,
        "labels",
        &[
            ("UK LP", "PCS 7088", json!([{ "label": null, "catalog_number": "PCS 7088" }])),
            ("US LP", "SO-383", json!([{ "label": null, "catalog_number": "SO-383" }])),
        ],
    )
    .await;
}

/// GIVEN: two copies of Abbey Road with the same album and album artist, but
/// different labels: the 1969 original on Apple Records and the 1987 CD on
/// Parlophone. No release dates, catalog numbers, MusicBrainz ids or barcodes
/// to tell them apart.
///
/// EXPECTED: two separate releases, one per label.
#[laravel::test(app = crate::testing::create)]
async fn different_labels(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::Label,
        "labels",
        &[
            (
                "1969 Original",
                "Apple Records",
                json!([{ "label": "Apple Records", "catalog_number": null }]),
            ),
            ("1987 CD", "Parlophone", json!([{ "label": "Parlophone", "catalog_number": null }])),
        ],
    )
    .await;
}

/// GIVEN: two copies of the Abbey Road 50th anniversary edition with the same
/// album and album artist, but different media, as Picard writes them: the
/// CD and the 12" vinyl. No catalog numbers, MusicBrainz ids or barcodes to
/// tell them apart.
///
/// EXPECTED: two separate releases, one per media.
#[laravel::test(app = crate::testing::create)]
async fn different_media(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::OriginalMediaType,
        "mediums",
        &[
            ("CD", "CD", json!([{ "position": 1, "format": "CD", "title": null }])),
            (
                "Vinyl",
                "12\" Vinyl",
                json!([{ "position": 1, "format": "12\" Vinyl", "title": null }]),
            ),
        ],
    )
    .await;
}

/// GIVEN: two copies of Abbey Road with the same album and album artist, but
/// different release dates: the 1969 original and the 2019 anniversary
/// edition. No MusicBrainz ids or barcodes to tell them apart.
///
/// EXPECTED: two separate releases, one per release date.
#[laravel::test(app = crate::testing::create)]
async fn different_release_dates(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::ReleaseDate,
        "date",
        &[("1969", "1969-09-26", json!("1969-09-26")), ("2019", "2019-09-27", json!("2019-09-27"))],
    )
    .await;
}

/// GIVEN: The Beatles' "Let It Be" as both the album and the single of the
/// same name, with different release types. No release dates, MusicBrainz
/// ids or barcodes to tell them apart.
///
/// EXPECTED: two separate releases, one per release type.
#[laravel::test(app = crate::testing::create)]
async fn different_release_types(_app: Application) {
    assert_editions_split(
        "Let It Be",
        ItemKey::MusicBrainzReleaseType,
        "type",
        &[("Album", "album", json!("album")), ("Single", "single", json!("single"))],
    )
    .await;
}

/// GIVEN: two copies of Abbey Road with the same album and album artist, but
/// different release countries: the UK and the US pressing. No release
/// dates, MusicBrainz ids or barcodes to tell them apart.
///
/// EXPECTED: two separate releases, one per release country, since the
/// country is part of what makes a release, as in MusicBrainz.
#[laravel::test(app = crate::testing::create)]
async fn different_release_countries(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::ReleaseCountry,
        "country",
        &[("UK", "GB", json!("GB")), ("US", "US", json!("US"))],
    )
    .await;
}

async fn assert_editions_split(
    album: &str,
    key: ItemKey,
    field: &str,
    editions: &[(&str, &str, Value)],
) {
    let mut library = Library::new().await;
    for (edition, value, _) in editions {
        for track in ["01", "02"] {
            library.add(
                &format!("The Beatles/{album} ({edition})/{track}"),
                &[
                    (ItemKey::AlbumTitle, album),
                    (ItemKey::AlbumArtist, "The Beatles"),
                    (ItemKey::TrackArtist, "The Beatles"),
                    (key, value),
                ],
            );
        }
    }

    library.scan().await;

    let expected_releases: Vec<[String; 2]> = editions
        .iter()
        .map(|(edition, _, _)| {
            ["01", "02"].map(|track| format!("The Beatles/{album} ({edition})/{track}"))
        })
        .collect();
    assert_eq!(library.releases().await, expected_releases);

    let expected_values: Vec<Value> = editions
        .iter()
        .map(|(_, _, expected)| json!({ "title": album, field: expected }))
        .collect();
    assert_eq!(library.release_fields(&["title", field]).await, expected_values);
}

const WHITE_ALBUM: [(ItemKey, &str); 3] = [
    (ItemKey::AlbumTitle, "The Beatles"),
    (ItemKey::AlbumArtist, "The Beatles"),
    (ItemKey::TrackArtist, "The Beatles"),
];

/// GIVEN: Abbey Road in one directory, consistently tagged, except that one
/// track has a different label ("Apple" instead of "Apple Records"). No
/// MusicBrainz ids or barcodes to match on.
///
/// EXPECTED: two separate releases. Unlike a missing field, a different field
/// contradicts the other tracks, so it splits the release even within one
/// directory, and each label is kept as tagged.
#[laravel::test(app = crate::testing::create)]
async fn release_field_differs_on_one_track(_app: Application) {
    let mut library = Library::new().await;
    for (path, title, label) in [
        ("The Beatles/Abbey Road/01 Come Together", "Come Together", "Apple Records"),
        ("The Beatles/Abbey Road/02 Something", "Something", "Apple Records"),
        ("The Beatles/Abbey Road/16 The End", "The End", "Apple"),
    ] {
        library.add(
            path,
            &[
                (ItemKey::AlbumTitle, "Abbey Road"),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackArtist, "The Beatles"),
                (ItemKey::ReleaseDate, "1969-09-26"),
                (ItemKey::Label, label),
                (ItemKey::TrackTitle, title),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            &["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"][..],
            &["The Beatles/Abbey Road/16 The End"],
        ]
    );
    let label = |label| json!([{ "label": label, "catalog_number": null }]);
    assert_eq!(
        library.release_fields(&["title", "labels"]).await,
        [
            json!({ "title": "Abbey Road", "labels": label("Apple Records") }),
            json!({ "title": "Abbey Road", "labels": label("Apple") }),
        ]
    );
}

/// GIVEN: Abbey Road, consistently tagged, except that each of the later
/// tracks is missing one field the others have: barcode, label, catalog
/// number, release date, track total or media. No MusicBrainz ids to match
/// on.
///
/// EXPECTED: one release. A missing field doesn't contradict the other tracks,
/// so those tracks still join the release. The release takes each release
/// field from the tracks that have it, and the track total stays in the tags
/// of the files that have it, since it is a per-medium field.
#[laravel::test(app = crate::testing::create)]
async fn release_field_missing_on_one_track(_app: Application) {
    let edition = [
        (ItemKey::Barcode, "094638246824"),
        (ItemKey::Label, "Apple Records"),
        (ItemKey::CatalogNumber, "0946 3 82468 2 4"),
        (ItemKey::ReleaseDate, "2009-09-09"),
        (ItemKey::TrackTotal, "17"),
        (ItemKey::OriginalMediaType, "CD"),
    ];
    let tracks = [
        ("01", None),
        ("02", Some(ItemKey::Barcode)),
        ("03", Some(ItemKey::Label)),
        ("04", Some(ItemKey::CatalogNumber)),
        ("05", Some(ItemKey::ReleaseDate)),
        ("06", Some(ItemKey::TrackTotal)),
        ("07", Some(ItemKey::OriginalMediaType)),
    ];

    let mut library = Library::new().await;
    for (track_number, missing) in tracks {
        let present = edition.iter().filter(|(key, _)| Some(*key) != missing).copied();
        let tags: Vec<(ItemKey, &str)> = [
            (ItemKey::AlbumTitle, "Abbey Road"),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::TrackArtist, "The Beatles"),
            (ItemKey::TrackNumber, track_number),
        ]
        .into_iter()
        .chain(present)
        .collect();
        library.add(&format!("The Beatles/Abbey Road/{track_number}"), &tags);
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [tracks.map(|(track_number, _)| format!("The Beatles/Abbey Road/{track_number}"))]
    );
    assert_eq!(
        library.release_fields(&["title", "barcode", "labels", "date", "mediums"]).await,
        [json!({
            "title": "Abbey Road",
            "barcode": "094638246824",
            "labels": [{ "label": "Apple Records", "catalog_number": "0946 3 82468 2 4" }],
            "date": "2009-09-09",
            "mediums": [{ "position": 1, "format": "CD", "title": null }],
        })]
    );
    let total: &[&str] = &["17"];
    assert_eq!(
        library.tag(ItemKey::TrackTotal).await,
        [total, total, total, total, total, &[], total]
    );
}

/// GIVEN: Abbey Road in one directory, where the release dates are the same
/// day but written differently: a plain date and two ISO 8601 timestamps with
/// different times ("1969-09-26T12:15:01" and "1969-09-26T00:00:00"). No
/// MusicBrainz ids or barcodes to match on.
///
/// EXPECTED: one release. A time after the date is dropped, so all three dates
/// are the same day and the release has the plain date. Each file keeps its
/// release date as tagged.
#[laravel::test(app = crate::testing::create)]
async fn date_with_time(_app: Application) {
    let release_dates = ["1969-09-26", "1969-09-26T12:15:01", "1969-09-26T00:00:00"];

    let mut library = Library::new().await;
    for (track_number, release_date) in ["01", "02", "03"].into_iter().zip(release_dates) {
        library.add(
            &format!("The Beatles/Abbey Road/{track_number}"),
            &[
                (ItemKey::AlbumTitle, "Abbey Road"),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackNumber, track_number),
                (ItemKey::ReleaseDate, release_date),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [["The Beatles/Abbey Road/01", "The Beatles/Abbey Road/02", "The Beatles/Abbey Road/03"]]
    );
    assert_eq!(library.release_fields(&["date"]).await, [json!({ "date": "1969-09-26" })]);
    assert_eq!(
        library.tag(ItemKey::ReleaseDate).await,
        release_dates.map(|release_date| [release_date])
    );
}

/// GIVEN: three copies of Abbey Road with the same album and album artist, but
/// release dates in different formats: year only (1969), year and month
/// (1969-09) and a full date (1969-09-26). No MusicBrainz ids or barcodes to
/// tell them apart.
///
/// EXPECTED: three separate releases, one per release date. Dates have to
/// match exactly, so a less precise date is a different date, and each date
/// is kept as tagged.
#[laravel::test(app = crate::testing::create)]
async fn different_date_formats(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::ReleaseDate,
        "date",
        &[
            ("Full Date", "1969-09-26", json!("1969-09-26")),
            ("Year", "1969", json!("1969")),
            ("Year-Month", "1969-09", json!("1969-09")),
        ],
    )
    .await;
}

/// GIVEN: two copies of Abbey Road with the same album and album artist,
/// tagged the way Picard writes the release date: in the DATE (Vorbis) or
/// TDRC (ID3v2.4) tag, which lofty reads as the recording date, while the
/// RELEASEDATE tag is left empty. The two copies have different dates: the
/// 1969 original and the 2019 anniversary edition.
///
/// EXPECTED: two separate releases, one per date. Without a release date tag,
/// the release date falls back to the recording date.
#[laravel::test(app = crate::testing::create)]
async fn release_date_from_recording_date(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::RecordingDate,
        "date",
        &[("1969", "1969-09-26", json!("1969-09-26")), ("2019", "2019-09-27", json!("2019-09-27"))],
    )
    .await;
}

/// GIVEN: two copies of Abbey Road with the same album and album artist, with
/// only a YEAR tag and no release or recording date. The two copies have
/// different years: the 1969 original and the 2019 anniversary edition.
///
/// EXPECTED: two separate releases, one per year. Without a release or
/// recording date, the release date falls back to the year.
#[laravel::test(app = crate::testing::create)]
async fn release_date_from_year(_app: Application) {
    assert_editions_split(
        "Abbey Road",
        ItemKey::Year,
        "date",
        &[("1969", "1969", json!("1969")), ("2019", "2019", json!("2019"))],
    )
    .await;
}

/// GIVEN: a live album where every track has the same release date, but the
/// recording dates differ from track to track, one per concert night.
///
/// EXPECTED: one release. The release date takes precedence over the recording
/// date, so the differing recording dates don't split the release. Each file
/// keeps its own recording date.
#[laravel::test(app = crate::testing::create)]
async fn release_date_preferred_over_recording_date(_app: Application) {
    let mut library = Library::new().await;
    for (path, title, recording_date) in [
        ("The Who/Live at Leeds/01 Young Man Blues", "Young Man Blues", "1970-02-14"),
        ("The Who/Live at Leeds/02 Substitute", "Substitute", "1970-02-15"),
    ] {
        library.add(
            path,
            &[
                (ItemKey::AlbumTitle, "Live at Leeds"),
                (ItemKey::AlbumArtist, "The Who"),
                (ItemKey::ReleaseDate, "1970-05-16"),
                (ItemKey::RecordingDate, recording_date),
                (ItemKey::TrackTitle, title),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [["The Who/Live at Leeds/01 Young Man Blues", "The Who/Live at Leeds/02 Substitute"]]
    );
    assert_eq!(library.release_fields(&["date"]).await, [json!({ "date": "1970-05-16" })]);
    assert_eq!(library.tag(ItemKey::RecordingDate).await, [["1970-02-14"], ["1970-02-15"]]);
}

/// GIVEN: the White Album, a two-disc release. All tracks share the same
/// release tags, but they are spread across disc 1 and disc 2, and the track
/// numbers restart on each disc.
///
/// EXPECTED: one release, since the discs belong to the same release. It has
/// a medium per disc number, and each recording is on the medium of its disc
/// number.
#[laravel::test(app = crate::testing::create)]
async fn different_disc_numbers(_app: Application) {
    let tracks = [
        ("Disc 1/01 Back in the U.S.S.R.", "Back in the U.S.S.R.", "1", "1"),
        ("Disc 1/02 Dear Prudence", "Dear Prudence", "2", "1"),
        ("Disc 2/01 Birthday", "Birthday", "1", "2"),
        ("Disc 2/02 Yer Blues", "Yer Blues", "2", "2"),
    ];

    let mut library = Library::new().await;
    for (path, title, track_number, disc_number) in tracks {
        library.add(
            &format!("The Beatles/The Beatles/{path}"),
            &[
                &WHITE_ALBUM[..],
                &[
                    (ItemKey::TrackTitle, title),
                    (ItemKey::TrackNumber, track_number),
                    (ItemKey::DiscNumber, disc_number),
                    (ItemKey::DiscTotal, "2"),
                ],
            ]
            .concat(),
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [tracks.map(|(path, ..)| format!("The Beatles/The Beatles/{path}"))]
    );
    assert_eq!(
        library.release_fields(&["mediums"]).await,
        [json!({
            "mediums": [
                { "position": 1, "format": null, "title": null },
                { "position": 2, "format": null, "title": null },
            ],
        })]
    );
    assert_eq!(
        library.recording_fields(&["title", "position", "medium"]).await,
        [
            json!({ "title": "Back in the U.S.S.R.", "position": 1, "medium": 1 }),
            json!({ "title": "Dear Prudence", "position": 2, "medium": 1 }),
            json!({ "title": "Birthday", "position": 1, "medium": 2 }),
            json!({ "title": "Yer Blues", "position": 2, "medium": 2 }),
        ]
    );
}

/// GIVEN: two copies of Taylor Swift's 1989 with the same tags: the standard
/// edition with 13 tracks and the deluxe edition with 16 tracks. The deluxe
/// edition isn't tagged as such, so the track total is the only tag that
/// tells them apart.
///
/// EXPECTED: two separate releases, one per track total. Track totals are
/// compared per disc, and tracks without a disc number count as one disc, so
/// the two editions disagree on the same disc. Each recording keeps its track
/// number.
#[laravel::test(app = crate::testing::create)]
async fn different_track_totals(_app: Application) {
    let mut library = Library::new().await;
    for (path, track_number, track_total) in [
        ("1989 (Standard)/01", "1", "13"),
        ("1989 (Standard)/02", "2", "13"),
        ("1989 (Deluxe)/01", "1", "16"),
        ("1989 (Deluxe)/02", "2", "16"),
        ("1989 (Deluxe)/14", "14", "16"),
    ] {
        library.add(
            &format!("Taylor Swift/{path}"),
            &[
                (ItemKey::AlbumTitle, "1989"),
                (ItemKey::AlbumArtist, "Taylor Swift"),
                (ItemKey::TrackArtist, "Taylor Swift"),
                (ItemKey::TrackNumber, track_number),
                (ItemKey::TrackTotal, track_total),
            ],
        );
    }

    library.scan().await;

    assert_1989_editions_split(&library).await;
}

/// GIVEN: two copies of Taylor Swift's 1989 like in `different_track_totals`,
/// but without separate total tags: the totals are in the track and disc
/// number tags as "number/total", as in the TRCK and TPOS of older MP3s.
///
/// EXPECTED: two separate releases, one per track total. The number and total
/// are split, so the recordings get the track number and the medium of the
/// disc number.
#[laravel::test(app = crate::testing::create)]
async fn number_and_total_in_one_tag(_app: Application) {
    let mut library = Library::new().await;
    for (path, track_number) in [
        ("1989 (Standard)/01", "1/13"),
        ("1989 (Standard)/02", "2/13"),
        ("1989 (Deluxe)/01", "1/16"),
        ("1989 (Deluxe)/02", "2/16"),
        ("1989 (Deluxe)/14", "14/16"),
    ] {
        library.add(
            &format!("Taylor Swift/{path}"),
            &[
                (ItemKey::AlbumTitle, "1989"),
                (ItemKey::AlbumArtist, "Taylor Swift"),
                (ItemKey::TrackArtist, "Taylor Swift"),
                (ItemKey::TrackNumber, track_number),
                (ItemKey::DiscNumber, "1/1"),
            ],
        );
    }

    library.scan().await;

    assert_1989_editions_split(&library).await;
    assert_eq!(library.recording_fields(&["medium"]).await, vec![json!({ "medium": 1 }); 5]);
}

async fn assert_1989_editions_split(library: &Library) {
    assert_eq!(
        library.releases().await,
        [
            vec![
                "Taylor Swift/1989 (Deluxe)/01",
                "Taylor Swift/1989 (Deluxe)/02",
                "Taylor Swift/1989 (Deluxe)/14"
            ],
            vec!["Taylor Swift/1989 (Standard)/01", "Taylor Swift/1989 (Standard)/02"],
        ]
    );
    assert_eq!(
        library.recording_fields(&["position"]).await,
        [1, 2, 14, 1, 2].map(|position| json!({ "position": position }))
    );
}

/// GIVEN: two copies of the White Album, with 17 tracks on disc 1 and 13 on
/// disc 2, so the track total differs between the discs of each copy. The
/// copies have the same tags, except that the second one has two bonus tracks
/// on disc 2, which makes its disc 2 track total 15. No MusicBrainz ids or
/// barcodes to tell them apart.
///
/// EXPECTED: two separate releases. Track totals are compared per disc: the
/// different totals of disc 1 and disc 2 within a copy don't split it, but
/// the different disc 2 totals of the two copies do. Each file keeps its
/// track total as tagged.
#[laravel::test(app = crate::testing::create)]
async fn different_track_totals_per_disc(_app: Application) {
    let tracks = [
        ("The Beatles/Disc 1/01", "1", "17"),
        ("The Beatles/Disc 2/01", "2", "13"),
        ("The Beatles (Bonus Tracks)/Disc 1/01", "1", "17"),
        ("The Beatles (Bonus Tracks)/Disc 2/01", "2", "15"),
    ];

    let mut library = Library::new().await;
    for (path, disc_number, track_total) in tracks {
        library.add(
            &format!("The Beatles/{path}"),
            &[
                &WHITE_ALBUM[..],
                &[
                    (ItemKey::TrackNumber, "1"),
                    (ItemKey::TrackTotal, track_total),
                    (ItemKey::DiscNumber, disc_number),
                    (ItemKey::DiscTotal, "2"),
                ],
            ]
            .concat(),
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            [
                "The Beatles/The Beatles (Bonus Tracks)/Disc 1/01",
                "The Beatles/The Beatles (Bonus Tracks)/Disc 2/01"
            ],
            ["The Beatles/The Beatles/Disc 1/01", "The Beatles/The Beatles/Disc 2/01"],
        ]
    );
    assert_eq!(
        library.recording_fields(&["medium"]).await,
        [1, 2, 1, 2].map(|medium| json!({ "medium": medium }))
    );
    assert_eq!(
        library.tag(ItemKey::TrackTotal).await,
        ["17", "15", "17", "13"].map(|track_total| [track_total])
    );
}

/// GIVEN: the White Album, a two-disc release, but without any disc number
/// tags. The track numbers restart on each disc, so different tracks share the
/// same track number.
///
/// EXPECTED: one release, since a repeated track number doesn't split a
/// release. Each recording keeps its own track number.
#[laravel::test(app = crate::testing::create)]
async fn track_number_collision(_app: Application) {
    let tracks = [
        ("1-01 Back in the U.S.S.R.", "Back in the U.S.S.R.", "1"),
        ("1-02 Dear Prudence", "Dear Prudence", "2"),
        ("2-01 Birthday", "Birthday", "1"),
        ("2-02 Yer Blues", "Yer Blues", "2"),
    ];

    let mut library = Library::new().await;
    for (path, title, track_number) in tracks {
        library.add(
            &format!("The Beatles/The Beatles/{path}"),
            &[
                &WHITE_ALBUM[..],
                &[(ItemKey::TrackTitle, title), (ItemKey::TrackNumber, track_number)],
            ]
            .concat(),
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [tracks.map(|(path, ..)| format!("The Beatles/The Beatles/{path}"))]
    );
    assert_eq!(
        library.recording_fields(&["title", "position"]).await,
        [
            json!({ "title": "Back in the U.S.S.R.", "position": 1 }),
            json!({ "title": "Dear Prudence", "position": 2 }),
            json!({ "title": "Birthday", "position": 1 }),
            json!({ "title": "Yer Blues", "position": 2 }),
        ]
    );
}

/// GIVEN: Sgt. Pepper's in one directory, where one track's album title uses a
/// typographic apostrophe (’) instead of a straight one ('). No MusicBrainz
/// ids or barcodes to match on.
///
/// EXPECTED: two separate releases, one per album title. Like differences in
/// case, different punctuation characters are not forgiven, and each title is
/// kept as tagged.
#[laravel::test(app = crate::testing::create)]
async fn album_titles_differ_in_apostrophe(_app: Application) {
    const STRAIGHT: &str = "Sgt. Pepper's Lonely Hearts Club Band";
    const TYPOGRAPHIC: &str = "Sgt. Pepper’s Lonely Hearts Club Band";

    let mut library = Library::new().await;
    for (track_number, album) in [("01", STRAIGHT), ("02", TYPOGRAPHIC)] {
        library.add(
            &format!("The Beatles/Sgt. Pepper/{track_number}"),
            &[
                (ItemKey::AlbumTitle, album),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackNumber, track_number),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [["The Beatles/Sgt. Pepper/01"], ["The Beatles/Sgt. Pepper/02"]]
    );
    assert_eq!(
        library.release_fields(&["title"]).await,
        [json!({ "title": STRAIGHT }), json!({ "title": TYPOGRAPHIC })]
    );
}

/// GIVEN: Abbey Road in one directory, where the album titles differ only in
/// case or surrounding whitespace: "Abbey Road", "abbey road" and "Abbey Road "
/// (with a trailing space). No MusicBrainz ids or barcodes to match on.
///
/// EXPECTED: two separate releases. Surrounding whitespace is trimmed from
/// every text tag, so "Abbey Road " joins "Abbey Road". Case is compared
/// exactly, so "abbey road" is a release of its own, kept as tagged.
#[laravel::test(app = crate::testing::create)]
async fn album_titles_differ_in_case_and_whitespace(_app: Application) {
    let mut library = Library::new().await;
    for (track_number, album) in [("01", "Abbey Road"), ("02", "abbey road"), ("16", "Abbey Road ")]
    {
        library.add(
            &format!("The Beatles/Abbey Road/{track_number}"),
            &[
                (ItemKey::AlbumTitle, album),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackNumber, track_number),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [
            vec!["The Beatles/Abbey Road/01", "The Beatles/Abbey Road/16"],
            vec!["The Beatles/Abbey Road/02"],
        ]
    );
    assert_eq!(
        library.release_fields(&["title"]).await,
        [json!({ "title": "Abbey Road" }), json!({ "title": "abbey road" })]
    );
}

/// GIVEN: Abbey Road, consistently tagged except for the genre: each track has
/// its own genre.
///
/// EXPECTED: one release, since a track's genre doesn't split the release. The
/// release has the genres of all its tracks in track order, and each file
/// keeps its own genre.
#[laravel::test(app = crate::testing::create)]
async fn release_genres_from_all_tracks(_app: Application) {
    let tracks = [("01", "Blues Rock"), ("02", "Pop Rock"), ("07", "Folk Rock")];

    let mut library = Library::new().await;
    // Added in reverse, so the genres can't come out in the order the
    // files were scanned
    for (track_number, genre) in tracks.iter().rev() {
        library.add(
            &format!("The Beatles/Abbey Road/{track_number}"),
            &[
                (ItemKey::AlbumTitle, "Abbey Road"),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackNumber, track_number),
                (ItemKey::Genre, genre),
            ],
        );
    }

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [tracks.map(|(track_number, _)| format!("The Beatles/Abbey Road/{track_number}"))]
    );
    let release = Release::query().first().await.unwrap().unwrap();
    assert_eq!(release.genres.0, ["Blues Rock", "Pop Rock", "Folk Rock"]);
    assert_eq!(library.tag(ItemKey::Genre).await, tracks.map(|(_, genre)| [genre]));
}

/// GIVEN: Abbey Road with tracks on two discs: one without a disc number,
/// some without a track number.
///
/// EXPECTED: one release, whose tracklist is in order of disc, the one without
/// a disc number on disc 1, then of track number, those without one last,
/// then of path.
#[laravel::test(app = crate::testing::create)]
async fn release_order(_app: Application) {
    let tracks = [
        ("a", None, Some("1")),
        ("b", Some("1"), Some("2")),
        ("z", Some("1"), None),
        ("c", Some("2"), Some("1")),
        ("w", Some("2"), None),
        ("x", Some("2"), None),
    ];

    let mut library = Library::new().await;
    for &(name, disc_number, track_number) in tracks.iter().rev() {
        let mut tags = ABBEY_ROAD.to_vec();
        tags.extend(disc_number.map(|disc_number| (ItemKey::DiscNumber, disc_number)));
        tags.extend(track_number.map(|track_number| (ItemKey::TrackNumber, track_number)));
        library.add(&format!("The Beatles/Abbey Road/{name}"), &tags);
    }

    library.scan().await;

    let [release]: [Release; 1] = Release::query().get().await.unwrap().try_into().unwrap();
    let recordings = release.tracklist().await.unwrap();
    let paths: Vec<String> = recordings
        .into_iter()
        .map(|recording| library.without_extension(recording.path.clone()))
        .collect();
    assert_eq!(paths, tracks.map(|(name, ..)| format!("The Beatles/Abbey Road/{name}")));
}

/// GIVEN: Abbey Road, whose tracks are tagged with genres that come back in
/// another case, accented ones too.
///
/// EXPECTED: the release has each genre once, in the spelling of the first
/// track tagged with it.
#[laravel::test(app = crate::testing::create)]
async fn release_genres_once_in_first_spelling(_app: Application) {
    let tracks =
        [("01", "Électro"), ("02", "Rock"), ("03", "électro"), ("04", "ROCK"), ("05", "Jazz")];

    let mut library = Library::new().await;
    for (track_number, genre) in tracks.iter().rev() {
        library.add(
            &format!("The Beatles/Abbey Road/{track_number}"),
            &[&ABBEY_ROAD[..], &[(ItemKey::TrackNumber, track_number), (ItemKey::Genre, genre)]]
                .concat(),
        );
    }

    library.scan().await;

    assert_eq!(
        library.release_fields(&["genres"]).await,
        [json!({ "genres": ["Électro", "Rock", "Jazz"] })]
    );
}

/// GIVEN: Abbey Road, scanned once, with one track in a separate downloads
/// directory. Then that file is moved into the album's directory. Its tags and
/// audio stay the same.
///
/// EXPECTED: after the rescan, the moved file is still the same recording, now
/// with the new path, and the release is still the same release.
#[laravel::test(app = crate::testing::create)]
async fn move_file(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "Downloads/02 Something", "tone2", "Something");
    library.scan().await;
    let before = library.ids().await;

    library.move_file("Downloads/02 Something", "The Beatles/Abbey Road/02 Something");
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"]]
    );
    assert_eq!(
        after["The Beatles/Abbey Road/01 Come Together"],
        before["The Beatles/Abbey Road/01 Come Together"]
    );
    assert_eq!(after["The Beatles/Abbey Road/02 Something"], before["Downloads/02 Something"]);
}

/// GIVEN: Abbey Road, scanned once. Then the album's directory is renamed,
/// which moves every file at once. The tags and audio stay the same.
///
/// EXPECTED: after the rescan, every recording is still the same recording, now
/// with its new path, and the release is still the same release.
#[laravel::test(app = crate::testing::create)]
async fn move_album_directory(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Unsorted/abbey road/01", "tone1", "Come Together");
    add_abbey_road_track(&mut library, "Unsorted/abbey road/02", "tone2", "Something");
    library.scan().await;
    let before = library.ids().await;

    library.move_dir("Unsorted/abbey road", "The Beatles/Abbey Road (1969)");
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [["The Beatles/Abbey Road (1969)/01", "The Beatles/Abbey Road (1969)/02"]]
    );
    for track_number in ["01", "02"] {
        assert_eq!(
            after[&format!("The Beatles/Abbey Road (1969)/{track_number}")],
            before[&format!("Unsorted/abbey road/{track_number}")]
        );
    }
}

/// GIVEN: Abbey Road, scanned once, where the file names of the first two
/// tracks were mixed up. Then the two files are renamed to swap their paths.
/// Each file's tags and audio stay the same.
///
/// EXPECTED: after the rescan, each recording follows its tags, not its path:
/// the recording that was at "01 Something" is now at "02 Something", and the
/// other way round. Neither is mistaken for a retag of the file that used to be
/// at its path.
#[laravel::test(app = crate::testing::create)]
async fn swapped_file_names(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/01 Something", "tone2", "Something");
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/02 Come Together",
        "tone1",
        "Come Together",
    );
    library.scan().await;
    let before = library.ids().await;

    library.move_file("The Beatles/Abbey Road/01 Something", "The Beatles/Abbey Road/swap");
    library.move_file(
        "The Beatles/Abbey Road/02 Come Together",
        "The Beatles/Abbey Road/01 Come Together",
    );
    library.move_file("The Beatles/Abbey Road/swap", "The Beatles/Abbey Road/02 Something");
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"]]
    );
    assert_eq!(
        after["The Beatles/Abbey Road/01 Come Together"],
        before["The Beatles/Abbey Road/02 Come Together"]
    );
    assert_eq!(
        after["The Beatles/Abbey Road/02 Something"],
        before["The Beatles/Abbey Road/01 Something"]
    );
}

/// GIVEN: Abbey Road, scanned once. Then one track is retagged in place to fix
/// a typo in its title. Its path and audio stay the same.
///
/// EXPECTED: after the rescan, the retagged track is still the same recording
/// with the new title, and the release is still the same release.
#[laravel::test(app = crate::testing::create)]
async fn retag_in_place(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/02 Something", "tone2", "Somethign");
    library.scan().await;
    let before = library.ids().await;

    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/02 Something", "tone2", "Something");
    library.scan().await;

    assert_eq!(library.ids().await, before);
    assert_eq!(
        library.recording_fields(&["title"]).await,
        [json!({ "title": "Come Together" }), json!({ "title": "Something" })]
    );
}

/// GIVEN: Abbey Road with a typo in the album title on every track ("Abby
/// Road"), scanned once. Then every track is retagged in place to fix the album
/// title.
///
/// EXPECTED: after the rescan, every recording is still the same recording, and
/// since all of them moved to the corrected release together, it is still the
/// same release, now with the corrected title.
#[laravel::test(app = crate::testing::create)]
async fn retag_album_title(_app: Application) {
    let tracks = [
        ("The Beatles/Abbey Road/01 Come Together", "tone1", "Come Together"),
        ("The Beatles/Abbey Road/02 Something", "tone2", "Something"),
    ];

    let mut library = Library::new().await;
    let tag = |library: &mut Library, album| {
        for (path, audio, title) in tracks {
            library.add_audio(
                path,
                audio,
                &[
                    (ItemKey::AlbumTitle, album),
                    (ItemKey::AlbumArtist, "The Beatles"),
                    (ItemKey::TrackTitle, title),
                ],
            );
        }
    };
    tag(&mut library, "Abby Road");
    library.scan().await;
    let before = library.ids().await;

    tag(&mut library, "Abbey Road");
    library.scan().await;

    assert_eq!(library.releases().await, [tracks.map(|(path, ..)| path)]);
    assert_eq!(library.ids().await, before);
    assert_eq!(library.release_fields(&["title"]).await, [json!({ "title": "Abbey Road" })]);
}

/// GIVEN: an untidy copy of Abbey Road, scanned once: generic file names, a
/// typo in the album title and no track titles. Then it is fixed the way
/// MusicBrainz Picard saves files: every file is retagged and moved to a new
/// path in the same step, so neither the path nor the recording identity
/// match the previous scan. Only the audio stays the same.
///
/// EXPECTED: after the rescan, every file is a new recording on a new release,
/// since nothing tells which earlier file it is. The old recordings are
/// missing.
#[laravel::test(app = crate::testing::create)]
async fn retag_and_move(_app: Application) {
    let mut library = Library::new().await;
    for (path, audio) in
        [("Downloads/abbey/track01", "tone1"), ("Downloads/abbey/track02", "tone2")]
    {
        library.add_audio(
            path,
            audio,
            &[(ItemKey::AlbumTitle, "Abby Road"), (ItemKey::AlbumArtist, "The Beatles")],
        );
    }
    library.scan().await;
    let before = library.ids().await;

    library.remove("Downloads/abbey/track01");
    library.remove("Downloads/abbey/track02");
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/02 Something", "tone2", "Something");
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"]]
    );
    for (path, old_path) in [
        ("The Beatles/Abbey Road/01 Come Together", "Downloads/abbey/track01"),
        ("The Beatles/Abbey Road/02 Something", "Downloads/abbey/track02"),
    ] {
        let (recording, release) = after[path];
        let (old_recording, old_release) = before[old_path];
        assert_ne!(recording, old_recording, "{path}");
        assert_ne!(release, old_release, "{path}");
    }
    assert_eq!(
        library.missing().await,
        [
            ("Downloads/abbey/track01".to_owned(), before["Downloads/abbey/track01"].0),
            ("Downloads/abbey/track02".to_owned(), before["Downloads/abbey/track02"].0),
        ]
    );
}

/// GIVEN: Abbey Road, scanned once. Then one file is moved to another
/// directory and retagged in the same step, with a genre it didn't have,
/// which isn't part of its recording identity.
///
/// EXPECTED: after the rescan, the file is still the same recording on the
/// same release, with the new path and genre.
#[laravel::test(app = crate::testing::create)]
async fn move_and_retag_genre(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "Downloads/02 Something", "tone2", "Something");
    library.scan().await;
    let before = library.ids().await;

    library.remove("Downloads/02 Something");
    library.add_audio(
        "The Beatles/Abbey Road/02 Something",
        "tone2",
        &[&ABBEY_ROAD[..], &[(ItemKey::TrackTitle, "Something"), (ItemKey::Genre, "Pop")]].concat(),
    );
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(after["The Beatles/Abbey Road/02 Something"], before["Downloads/02 Something"]);
    let genres: [&[&str]; 2] = [&[], &["Pop"]];
    assert_eq!(library.tag(ItemKey::Genre).await, genres);
}

/// GIVEN: Abbey Road, scanned once. Then one file is replaced by a file with
/// other audio and other tags at the same path, as when a track is ripped
/// again.
///
/// EXPECTED: after the rescan, the file at that path is still the same
/// recording, with the new tags, since a file is matched by its path first.
#[laravel::test(app = crate::testing::create)]
async fn replaced_file_keeps_its_path_identity(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    library.scan().await;
    let before = library.ids().await;

    add_abbey_road_track(&mut library, "Abbey Road/01", "tone2", "Something");
    library.scan().await;

    assert_eq!(library.ids().await, before);
    assert_eq!(library.recording_fields(&["title"]).await, [json!({ "title": "Something" })]);
}

/// GIVEN: Abbey Road, scanned once. Then one of its three tracks is retagged
/// with a different album title, so the release splits in two.
///
/// EXPECTED: after the rescan, every recording is still the same recording. The
/// original release keeps its identity, since most of its recordings stayed on
/// it, and the retagged recording moves to a new release.
#[laravel::test(app = crate::testing::create)]
async fn release_identity_follows_majority(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/02 Something", "tone2", "Something");
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/07 Here Comes the Sun",
        "tone3",
        "Here Comes the Sun",
    );
    library.scan().await;
    let before = library.ids().await;

    library.add_audio(
        "The Beatles/Abbey Road/07 Here Comes the Sun",
        "tone3",
        &[
            (ItemKey::AlbumTitle, "1967-1970"),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::TrackTitle, "Here Comes the Sun"),
        ],
    );
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [
            vec!["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"],
            vec!["The Beatles/Abbey Road/07 Here Comes the Sun"],
        ]
    );
    for path in ["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"] {
        assert_eq!(after[path], before[path]);
    }
    let (recording, release) = after["The Beatles/Abbey Road/07 Here Comes the Sun"];
    let (old_recording, old_release) = before["The Beatles/Abbey Road/07 Here Comes the Sun"];
    assert_eq!(recording, old_recording);
    assert_ne!(release, old_release);
    assert_eq!(
        library.release_fields(&["title"]).await,
        [json!({ "title": "Abbey Road" }), json!({ "title": "1967-1970" })]
    );
}

/// GIVEN: Abbey Road with four tracks, scanned once. Then two of the tracks are
/// retagged with a different album title, so the release splits into two
/// halves of the same size.
///
/// EXPECTED: after the rescan, every recording is still the same recording,
/// but neither half keeps the release's identity: both halves have as many of
/// its recordings, so picking one would be a guess. Both become new releases.
#[laravel::test(app = crate::testing::create)]
async fn release_identity_split_evenly(_app: Application) {
    let tracks = [
        ("The Beatles/Abbey Road/01 Come Together", "tone1", "Come Together"),
        ("The Beatles/Abbey Road/02 Something", "tone2", "Something"),
        ("The Beatles/Abbey Road/07 Here Comes the Sun", "tone3", "Here Comes the Sun"),
        ("The Beatles/Abbey Road/16 The End", "empty", "The End"),
    ];

    let mut library = Library::new().await;
    for (path, audio, title) in tracks {
        add_abbey_road_track(&mut library, path, audio, title);
    }
    library.scan().await;
    let before = library.ids().await;
    let (_, old_release) = before["The Beatles/Abbey Road/01 Come Together"];

    for (path, audio, title) in &tracks[2..] {
        library.add_audio(
            path,
            audio,
            &[
                (ItemKey::AlbumTitle, "1967-1970"),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackTitle, title),
            ],
        );
    }
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [
            ["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"],
            ["The Beatles/Abbey Road/07 Here Comes the Sun", "The Beatles/Abbey Road/16 The End"],
        ]
    );
    for (path, ..) in tracks {
        let (recording, release) = after[path];
        assert_eq!(recording, before[path].0, "{path}");
        assert_ne!(release, old_release, "{path}");
    }
}

/// GIVEN: Abbey Road, scanned once. Then one file disappears, e.g. because it
/// was moved off the library for a while, and the library is rescanned. Later
/// the file comes back, at a different path, and the library is rescanned
/// again.
///
/// EXPECTED: while the file is gone, its recording is marked missing instead of
/// deleted, and keeps its identity. When the file comes back, it is matched by
/// its tags to the missing recording, which is restored at the new path, back
/// on its release.
#[laravel::test(app = crate::testing::create)]
async fn file_removed_and_restored(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    add_abbey_road_track(&mut library, "The Beatles/Abbey Road/02 Something", "tone2", "Something");
    library.scan().await;
    let before = library.ids().await;
    let (something, _) = before["The Beatles/Abbey Road/02 Something"];

    library.remove("The Beatles/Abbey Road/02 Something");
    library.scan().await;

    assert_eq!(library.releases().await, [["The Beatles/Abbey Road/01 Come Together"]]);
    assert_eq!(
        library.missing().await,
        [("The Beatles/Abbey Road/02 Something".to_owned(), something)]
    );

    add_abbey_road_track(&mut library, "Downloads/02 Something", "tone2", "Something");
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [["Downloads/02 Something", "The Beatles/Abbey Road/01 Come Together"]]
    );
    assert_eq!(after["Downloads/02 Something"], before["The Beatles/Abbey Road/02 Something"]);
    assert_eq!(
        after["The Beatles/Abbey Road/01 Come Together"],
        before["The Beatles/Abbey Road/01 Come Together"]
    );
    assert_eq!(library.missing().await, []);
}

/// GIVEN: Abbey Road, scanned once. Then one file is copied to two new paths
/// and the original is deleted, so two new files have the same tags as the
/// file that disappeared.
///
/// EXPECTED: no guess is made: the tags match two files equally well, so
/// neither of them takes over the old recording. Both become new recordings,
/// and the old recording stays missing.
#[laravel::test(app = crate::testing::create)]
async fn ambiguous_move(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    library.scan().await;
    let (old, _) = library.ids().await["The Beatles/Abbey Road/01 Come Together"];

    library.remove("The Beatles/Abbey Road/01 Come Together");
    for copy in ["Copy 1", "Copy 2"] {
        add_abbey_road_track(
            &mut library,
            &format!("The Beatles/Abbey Road ({copy})/01 Come Together"),
            "tone1",
            "Come Together",
        );
    }
    library.scan().await;

    let after = library.ids().await;
    assert_eq!(
        library.releases().await,
        [[
            "The Beatles/Abbey Road (Copy 1)/01 Come Together",
            "The Beatles/Abbey Road (Copy 2)/01 Come Together"
        ]]
    );
    let (copy_1, _) = after["The Beatles/Abbey Road (Copy 1)/01 Come Together"];
    let (copy_2, _) = after["The Beatles/Abbey Road (Copy 2)/01 Come Together"];
    assert_ne!(copy_1, old);
    assert_ne!(copy_2, old);
    assert_eq!(
        library.missing().await,
        [("The Beatles/Abbey Road/01 Come Together".to_owned(), old)]
    );
}

/// GIVEN: two copies of a track with the same tags, scanned once. Then both
/// are deleted and one new file with those tags shows up, so one new file has
/// the same tags as two files that disappeared.
///
/// EXPECTED: no guess is made: the new file matches both old files equally
/// well, so it takes over neither recording. It becomes a new recording, and
/// both old recordings stay missing.
#[laravel::test(app = crate::testing::create)]
async fn ambiguous_move_many_to_one(_app: Application) {
    let mut library = Library::new().await;
    for copy in ["Copy 1", "Copy 2"] {
        add_abbey_road_track(
            &mut library,
            &format!("The Beatles/Abbey Road ({copy})/01 Come Together"),
            "tone1",
            "Come Together",
        );
    }
    library.scan().await;
    let before = library.ids().await;
    let (copy_1, _) = before["The Beatles/Abbey Road (Copy 1)/01 Come Together"];
    let (copy_2, _) = before["The Beatles/Abbey Road (Copy 2)/01 Come Together"];

    library.remove("The Beatles/Abbey Road (Copy 1)/01 Come Together");
    library.remove("The Beatles/Abbey Road (Copy 2)/01 Come Together");
    add_abbey_road_track(
        &mut library,
        "The Beatles/Abbey Road/01 Come Together",
        "tone1",
        "Come Together",
    );
    library.scan().await;

    let (new, _) = library.ids().await["The Beatles/Abbey Road/01 Come Together"];
    assert_eq!(library.releases().await, [["The Beatles/Abbey Road/01 Come Together"]]);
    assert_ne!(new, copy_1);
    assert_ne!(new, copy_2);
    assert_eq!(
        library.missing().await,
        [
            ("The Beatles/Abbey Road (Copy 1)/01 Come Together".to_owned(), copy_1),
            ("The Beatles/Abbey Road (Copy 2)/01 Come Together".to_owned(), copy_2),
        ]
    );
}

/// GIVEN: Abbey Road, fully and consistently tagged.
///
/// EXPECTED: one release, every field filled in from the tags.
#[laravel::test(app = crate::testing::create)]
async fn fully_tagged(_app: Application) {
    let abbey_road = [
        (ItemKey::AlbumTitle, "Abbey Road"),
        (ItemKey::AlbumArtist, "The Beatles"),
        (ItemKey::TrackArtist, "The Beatles"),
        (ItemKey::Genre, "Rock"),
        (ItemKey::Label, "Apple Records"),
        (ItemKey::MusicBrainzReleaseType, "album"),
        (ItemKey::Barcode, "094638246824"),
        (ItemKey::ReleaseDate, "1969-09-26"),
        (ItemKey::RecordingDate, "1969-09-26"),
        (ItemKey::MusicBrainzReleaseId, "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7"),
    ];

    let mut library = Library::new().await;
    library.add(
        "The Beatles/Abbey Road/01 Come Together",
        &[
            &abbey_road[..],
            &[
                (ItemKey::TrackTitle, "Come Together"),
                (ItemKey::TrackNumber, "1"),
                (ItemKey::Isrc, "GBAYE0601690"),
            ],
        ]
        .concat(),
    );
    library.add(
        "The Beatles/Abbey Road/02 Something",
        &[
            &abbey_road[..],
            &[
                (ItemKey::TrackTitle, "Something"),
                (ItemKey::TrackNumber, "2"),
                (ItemKey::Isrc, "GBAYE0601691"),
            ],
        ]
        .concat(),
    );
    library.add(
        "The Beatles/Abbey Road/16 The End",
        &[
            &abbey_road[..],
            &[
                (ItemKey::TrackTitle, "The End"),
                (ItemKey::TrackNumber, "16"),
                (ItemKey::Isrc, "GBAYE0601705"),
            ],
        ]
        .concat(),
    );

    library.scan().await;

    assert_eq!(
        library.releases().await,
        [[
            "The Beatles/Abbey Road/01 Come Together",
            "The Beatles/Abbey Road/02 Something",
            "The Beatles/Abbey Road/16 The End",
        ]],
    );
    assert_eq!(
        library
            .release_fields(&[
                "title",
                "albumartist",
                "labels",
                "type",
                "barcode",
                "date",
                "musicbrainz_id",
            ])
            .await,
        [json!({
            "title": "Abbey Road",
            "albumartist": solo("The Beatles"),
            "labels": [{ "label": "Apple Records", "catalog_number": null }],
            "type": "album",
            "barcode": "094638246824",
            "date": "1969-09-26",
            "musicbrainz_id": "9ee05b5f-ba40-4a27-8b70-a0c9bcda7bf7",
        })],
    );
    assert_eq!(
        library.recording_fields(&["title", "artist", "position"]).await,
        [
            json!({ "title": "Come Together", "artist": solo("The Beatles"), "position": 1 }),
            json!({ "title": "Something", "artist": solo("The Beatles"), "position": 2 }),
            json!({ "title": "The End", "artist": solo("The Beatles"), "position": 16 }),
        ],
    );
    assert_eq!(
        library.tag(ItemKey::Isrc).await,
        [["GBAYE0601690"], ["GBAYE0601691"], ["GBAYE0601705"]],
    );
}

/// GIVEN: Abbey Road, scanned once. Then one of its files can't be read any
/// more, as if it were corrupt.
///
/// EXPECTED: the rescan lists the file as a failure and leaves it as it was:
/// it isn't missing, and it is still the same recording on the same release.
#[laravel::test(app = crate::testing::create)]
async fn unreadable_file(_app: Application) {
    for mut library in [Library::new().await, Library::on_disk("flac").await] {
        add_abbey_road_track(
            &mut library,
            "The Beatles/Abbey Road/01 Come Together",
            "tone1",
            "Come Together",
        );
        add_abbey_road_track(
            &mut library,
            "The Beatles/Abbey Road/02 Something",
            "tone2",
            "Something",
        );
        library.scan().await;
        let before = library.ids().await;

        library.make_unreadable("The Beatles/Abbey Road/02 Something");
        library.scan().await;

        assert_eq!(
            library.releases().await,
            [["The Beatles/Abbey Road/01 Come Together", "The Beatles/Abbey Road/02 Something"]],
        );
        assert_eq!(library.ids().await, before);
        assert_eq!(library.missing().await, []);
    }
}

/// GIVEN: Abbey Road, scanned once, with one track in a separate downloads
/// directory. Then the downloads directory can't be listed any more.
///
/// EXPECTED: the rescan lists the directory as a failure, and the file in it
/// isn't missing, since it may still be there. It is still the same recording
/// on the same release.
#[laravel::test(app = crate::testing::create)]
async fn unreadable_directory(_app: Application) {
    for mut library in [Library::new().await, Library::on_disk("flac").await] {
        add_abbey_road_track(
            &mut library,
            "The Beatles/Abbey Road/01 Come Together",
            "tone1",
            "Come Together",
        );
        add_abbey_road_track(&mut library, "Downloads/02 Something", "tone2", "Something");
        library.scan().await;
        let before = library.ids().await;

        library.make_dir_unreadable("Downloads");
        library.scan().await;

        assert_eq!(
            library.releases().await,
            [["Downloads/02 Something", "The Beatles/Abbey Road/01 Come Together"]],
        );
        assert_eq!(library.ids().await, before);
        assert_eq!(library.missing().await, []);
    }
}

/// GIVEN: Abbey Road where every track is there twice, as files in two
/// different formats with identical tags, so there are two files for every
/// track number. No MusicBrainz ids or barcodes to match on. Every supported
/// format is one of the two once.
///
/// EXPECTED: one release containing the files of both formats. The file
/// format doesn't define the release, since an album can have tracks in
/// different formats.
#[laravel::test(app = crate::testing::create)]
async fn different_file_formats(_app: Application) {
    let extensions: Vec<_> = Format::iter().map(Format::extension).collect();
    for (index, &extension) in extensions.iter().enumerate() {
        let mut library = Library::on_disk(extension).await;
        let other = extensions[(index + 1) % extensions.len()];
        for (path, title, track_number) in
            [("01 Come Together", "Come Together", "1"), ("02 Something", "Something", "2")]
        {
            let tags = [
                (ItemKey::AlbumTitle, "Abbey Road"),
                (ItemKey::AlbumArtist, "The Beatles"),
                (ItemKey::TrackTitle, title),
                (ItemKey::TrackNumber, track_number),
            ];
            let path = format!("The Beatles/Abbey Road/{path}");
            library.add(&path, &tags);
            library.add_as(&path, other, &tags);
        }

        library.scan().await;

        let mut expected = [
            format!("The Beatles/Abbey Road/01 Come Together.{extension}"),
            format!("The Beatles/Abbey Road/01 Come Together.{other}"),
            format!("The Beatles/Abbey Road/02 Something.{extension}"),
            format!("The Beatles/Abbey Road/02 Something.{other}"),
        ];
        expected.sort();
        assert_eq!(
            library
                .query(
                    "SELECT json_group_array(path ORDER BY path)
                     FROM recordings
                     GROUP BY release_id",
                )
                .await,
            [json!(expected)],
        );
    }
}

/// GIVEN: Abbey Road as real files of each format, scanned once. Then one
/// track is moved to another directory and the other is retagged in place.
///
/// EXPECTED: after the rescan, both files are still the same recordings on the
/// same release, with the new path and the new title.
#[laravel::test(app = crate::testing::create)]
async fn every_format(_app: Application) {
    for extension in Format::iter().map(Format::extension) {
        let mut library = Library::on_disk(extension).await;
        add_abbey_road_track(
            &mut library,
            "The Beatles/Abbey Road/01 Come Together",
            "tone1",
            "Come Together",
        );
        add_abbey_road_track(
            &mut library,
            "The Beatles/Abbey Road/02 Something",
            "tone2",
            "Somethign",
        );
        library.scan().await;
        let before = library.ids().await;

        library.move_file("The Beatles/Abbey Road/01 Come Together", "Downloads/01 Come Together");
        add_abbey_road_track(
            &mut library,
            "The Beatles/Abbey Road/02 Something",
            "tone2",
            "Something",
        );
        library.scan().await;

        let after = library.ids().await;
        assert_eq!(
            library.releases().await,
            [["Downloads/01 Come Together", "The Beatles/Abbey Road/02 Something"]],
            "{extension}"
        );
        assert_eq!(
            after["Downloads/01 Come Together"], before["The Beatles/Abbey Road/01 Come Together"],
            "{extension}"
        );
        assert_eq!(
            after["The Beatles/Abbey Road/02 Something"],
            before["The Beatles/Abbey Road/02 Something"],
            "{extension}"
        );
        assert_eq!(
            library.recording_fields(&["title"]).await,
            [json!({ "title": "Come Together" }), json!({ "title": "Something" })],
            "{extension}"
        );
    }
}

/// GIVEN: a track of 100 ms of audio as a real file of each format.
///
/// EXPECTED: its duration is stored, give or take the padding some encoders
/// add.
#[laravel::test(app = crate::testing::create)]
async fn duration_of_every_format(_app: Application) {
    for extension in Format::iter().map(Format::extension) {
        let mut library = Library::on_disk(extension).await;
        add_abbey_road_track(&mut library, "01 Come Together", "tone1", "Come Together");

        library.scan().await;

        let durations = Recording::query().pluck(Recording::duration_ms).await.unwrap();
        let [Some(duration_ms)] = durations[..] else {
            panic!("{extension}: expected one file with a duration, got {durations:?}");
        };
        assert!((100..150).contains(&duration_ms), "{extension}: {duration_ms} ms");
    }
}

/// GIVEN: two tracks of Abbey Road, scanned once. Then one is retagged.
///
/// EXPECTED: the rescan reads only the retagged track, and keeps what the
/// first scan read of the other.
#[laravel::test(app = crate::testing::create)]
async fn unchanged_files_are_not_read(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Somethign");
    library.scan().await;
    let before = library.ids().await;

    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Something");
    let reads = library.scan_reading(ScanMode::Incremental).await;

    assert_eq!(reads, BTreeSet::from(["Abbey Road/02".to_owned()]));
    assert_eq!(library.ids().await, before);
    assert_eq!(
        library.recording_fields(&["title"]).await,
        [json!({ "title": "Come Together" }), json!({ "title": "Something" })],
    );
}

/// GIVEN: a track, scanned once. Then it is retagged with a longer title by
/// a tagger that keeps the mtime.
///
/// EXPECTED: the rescan reads it, since its size changed.
#[laravel::test(app = crate::testing::create)]
async fn file_with_changed_size_is_read(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Somethin");
    library.scan().await;
    let modified_at = library.modified_at("Abbey Road/02");

    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Something");
    library.set_modified_at("Abbey Road/02", modified_at);
    let reads = library.scan_reading(ScanMode::Incremental).await;

    assert_eq!(reads, BTreeSet::from(["Abbey Road/02".to_owned()]));
}

/// GIVEN: a track whose mtime is now, as if it had just been written.
///
/// EXPECTED: every scan reads it, since it could change again within the
/// precision of its mtime without the mtime changing.
#[laravel::test(app = crate::testing::create)]
async fn file_with_recent_mtime_is_read_again(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    library.set_modified_at("Abbey Road/01", Timestamp::now());
    library.scan().await;

    let reads = library.scan_reading(ScanMode::Incremental).await;

    assert_eq!(reads, BTreeSet::from(["Abbey Road/01".to_owned()]));
}

/// GIVEN: two tracks, scanned once, that don't change.
///
/// EXPECTED: a full rescan reads both anyway.
#[laravel::test(app = crate::testing::create)]
async fn full_scan_reads_every_file(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Something");
    library.scan().await;

    let reads = library.scan_reading(ScanMode::Full).await;

    assert_eq!(reads, BTreeSet::from(["Abbey Road/01".to_owned(), "Abbey Road/02".to_owned()]));
}

/// GIVEN: a track, scanned once, then gone for a scan, then back as it was.
///
/// EXPECTED: the scan it is back for doesn't read it, and it is the same
/// recording again.
#[laravel::test(app = crate::testing::create)]
async fn unchanged_file_that_comes_back_is_not_read(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    library.scan().await;
    let before = library.ids().await;
    let file = library.remove("Abbey Road/01");
    library.scan().await;

    library.restore("Abbey Road/01", file);
    let reads = library.scan_reading(ScanMode::Incremental).await;

    assert!(reads.is_empty(), "{reads:?}");
    assert_eq!(library.ids().await, before);
}

/// GIVEN: a real file, scanned once. Then its contents are replaced with as
/// many zeros, keeping its mtime, and later its mtime changes too.
///
/// EXPECTED: the rescan with the same size and mtime doesn't read it, so it
/// is still the same recording, and the rescan after the mtime changed reads
/// it and fails on it.
#[laravel::test(app = crate::testing::create)]
async fn unchanged_file_on_disk_is_not_read(_app: Application) {
    let mut library = Library::on_disk("flac").await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    library.write_files();
    let path = library.music_dir().join("Abbey Road/01.flac");
    let set_mtime = |seconds| {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    };
    set_mtime(60);
    library.scan_files().await;
    let before = library.ids().await;

    let size = usize::try_from(fs::metadata(&path).unwrap().len()).unwrap();
    fs::write(&path, vec![0; size]).unwrap();
    set_mtime(60);
    library.scan_files().await;

    assert_eq!(library.ids().await, before);

    set_mtime(120);
    library.make_unreadable("Abbey Road/01");
    library.scan_files().await;
}

/// GIVEN: two tracks of Abbey Road, scanned once.
///
/// EXPECTED: a rescan writes no rows, incremental or full, since the
/// database already has everything it finds.
#[laravel::test(app = crate::testing::create)]
async fn rescan_without_changes_writes_nothing(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Something");
    library.scan().await;

    assert_eq!(library.scan_writing(ScanMode::Incremental).await, 0);
    assert_eq!(library.scan_writing(ScanMode::Full).await, 0);
}

/// GIVEN: two tracks of Abbey Road, scanned once. Then one is retagged.
///
/// EXPECTED: the rescan writes two rows: the release and the retagged
/// recording.
#[laravel::test(app = crate::testing::create)]
async fn retag_writes_its_release_and_recording(_app: Application) {
    let mut library = Library::new().await;
    add_abbey_road_track(&mut library, "Abbey Road/01", "tone1", "Come Together");
    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Something");
    library.scan().await;

    add_abbey_road_track(&mut library, "Abbey Road/02", "tone2", "Something (Remastered)");

    assert_eq!(library.scan_writing(ScanMode::Incremental).await, 2);
}

/// GIVEN: two albums by The Beatles, scanned once. Then a track of one is
/// retagged as by Billy Preston, and later back.
///
/// EXPECTED: every credit of both albums has the one artist The Beatles.
/// Billy Preston exists while a track is credited to him, and is gone once
/// none is. A rescan leaves no old credit behind.
#[laravel::test(app = crate::testing::create)]
async fn artists_shared_and_deleted_when_unreferenced(_app: Application) {
    let track = |album, title, artist| {
        [
            (ItemKey::AlbumTitle, album),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::TrackArtist, artist),
            (ItemKey::TrackTitle, title),
        ]
    };
    let credits = "SELECT json_object('name', name) FROM credits ORDER BY name";
    let artists = "SELECT json_object('name', name) FROM artists ORDER BY name";
    let beatles = json!({ "name": "The Beatles" });
    let mut library = Library::new().await;
    library.add("Abbey Road/01", &track("Abbey Road", "Come Together", "The Beatles"));
    library.add("Let It Be/01", &track("Let It Be", "Two of Us", "The Beatles"));
    library.scan().await;
    assert_eq!(library.query(credits).await, vec![beatles.clone(); 4]);
    assert_eq!(library.query(artists).await, [json!({ "name": "The Beatles" })]);

    library.add("Let It Be/01", &track("Let It Be", "Two of Us", "Billy Preston"));
    library.scan().await;
    assert_eq!(
        library.query(artists).await,
        [json!({ "name": "Billy Preston" }), json!({ "name": "The Beatles" })]
    );

    library.add("Let It Be/01", &track("Let It Be", "Two of Us", "The Beatles"));
    library.scan().await;
    assert_eq!(library.query(credits).await, vec![beatles.clone(); 4]);
    assert_eq!(library.query(artists).await, [beatles]);
}

/// GIVEN: two albums whose album artists differ only in ASCII case.
///
/// EXPECTED: both credits have the same artist.
#[laravel::test(app = crate::testing::create)]
async fn artists_ignore_case(_app: Application) {
    let mut library = Library::new().await;
    library.add("Arrival/01", &[(ItemKey::AlbumTitle, "Arrival"), (ItemKey::AlbumArtist, "ABBA")]);
    library.add(
        "Voulez-Vous/01",
        &[(ItemKey::AlbumTitle, "Voulez-Vous"), (ItemKey::AlbumArtist, "Abba")],
    );

    library.scan().await;

    assert_eq!(
        library
            .query(
                "SELECT json_object('credit', credits.name, 'artist_id', artist_id)
                 FROM credits JOIN credit_artists ON credit_id = credits.id
                 ORDER BY credits.name",
            )
            .await,
        [json!({ "credit": "ABBA", "artist_id": 1 }), json!({ "credit": "Abba", "artist_id": 1 })]
    );
}

/// GIVEN: an album whose album artist has a sort name, scanned once. Then the
/// sort name is retagged, and later removed.
///
/// EXPECTED: the credit has the sort name as tagged, the new one after the
/// first rescan, and none after the second.
#[laravel::test(app = crate::testing::create)]
async fn credit_sort_name_follows_the_tags(_app: Application) {
    let track = |sort_name: Option<&'static str>| {
        let mut items = vec![
            (ItemKey::AlbumTitle, "Abbey Road"),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::TrackTitle, "Come Together"),
        ];
        items.extend(sort_name.map(|sort_name| (ItemKey::AlbumArtistSortOrder, sort_name)));
        items
    };
    let sort_names = "SELECT json_object('name', name, 'sort_name', sort_name) FROM credits";
    let mut library = Library::new().await;
    library.add("Abbey Road/01", &track(Some("Beatles, The")));
    library.scan().await;
    assert_eq!(
        library.query(sort_names).await,
        [json!({ "name": "The Beatles", "sort_name": "Beatles, The" })]
    );

    library.add("Abbey Road/01", &track(Some("Beatles")));
    library.scan().await;
    assert_eq!(
        library.query(sort_names).await,
        [json!({ "name": "The Beatles", "sort_name": "Beatles" })]
    );

    library.add("Abbey Road/01", &track(None));
    library.scan().await;

    assert_eq!(
        library.query(sort_names).await,
        [json!({ "name": "The Beatles", "sort_name": null })]
    );
}

/// GIVEN: a two-disc release, tagged with the media and a subtitle for the
/// second disc, and with two composers and a producer on a track.
///
/// EXPECTED: a medium per disc with its format and title, and the track
/// credited to both composers as one credit and to the producer.
#[laravel::test(app = crate::testing::create)]
async fn mediums_and_other_roles(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "Abbey Road/1-01",
        &[
            &ABBEY_ROAD[..],
            &[
                (ItemKey::DiscNumber, "1"),
                (ItemKey::OriginalMediaType, "CD"),
                (ItemKey::Composer, "John Lennon"),
                (ItemKey::Composer, "Paul McCartney"),
                (ItemKey::Producer, "George Martin"),
            ],
        ]
        .concat(),
    );
    library.add(
        "Abbey Road/2-01",
        &[
            &ABBEY_ROAD[..],
            &[
                (ItemKey::DiscNumber, "2"),
                (ItemKey::OriginalMediaType, "CD"),
                (ItemKey::SetSubtitle, "Demos"),
            ],
        ]
        .concat(),
    );

    library.scan().await;

    assert_eq!(
        library.release_fields(&["mediums"]).await,
        [json!({
            "mediums": [
                { "position": 1, "format": "CD", "title": null },
                { "position": 2, "format": "CD", "title": "Demos" },
            ],
        })]
    );
    assert_eq!(
        library.recording_fields(&["medium", "composer", "producer"]).await,
        [
            json!({
                "medium": 1,
                "composer": credit(
                    "John Lennon, Paul McCartney",
                    &["John Lennon", "Paul McCartney"],
                ),
                "producer": solo("George Martin"),
            }),
            json!({ "medium": 2, "composer": null, "producer": null }),
        ]
    );
}

/// GIVEN: recordings with matching join phrases, unmatched or case-mismatched
/// artist names, and paired vs fewer MusicBrainz artist IDs.
///
/// EXPECTED: join phrases are stored only when every artist name matches in
/// order, and MusicBrainz artist IDs are paired only when counts match.
#[laravel::test(app = crate::testing::create)]
async fn credit_join_phrases_and_musicbrainz_ids(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "01",
        &[
            (ItemKey::AlbumTitle, "Credits"),
            (ItemKey::TrackNumber, "1"),
            (ItemKey::TrackTitle, "One"),
            (ItemKey::TrackArtist, "A (feat. B)"),
            (ItemKey::TrackArtists, "A"),
            (ItemKey::TrackArtists, "B"),
            (ItemKey::MusicBrainzArtistId, "a-id"),
            (ItemKey::MusicBrainzArtistId, "b-id"),
        ],
    );
    library.add(
        "02",
        &[
            (ItemKey::AlbumTitle, "Credits"),
            (ItemKey::TrackNumber, "2"),
            (ItemKey::TrackTitle, "Two"),
            (ItemKey::TrackArtist, "C feat. D"),
            (ItemKey::TrackArtists, "C"),
            (ItemKey::TrackArtists, "E"),
            (ItemKey::MusicBrainzArtistId, "c-id"),
        ],
    );
    library.add(
        "03",
        &[
            (ItemKey::AlbumTitle, "Credits"),
            (ItemKey::TrackNumber, "3"),
            (ItemKey::TrackTitle, "Three"),
            (ItemKey::TrackArtist, "Prince and the Revolution"),
            (ItemKey::TrackArtists, "Prince"),
            (ItemKey::TrackArtists, "The Revolution"),
        ],
    );

    library.scan().await;

    assert_eq!(
        library
            .query(
                "SELECT json_object(
                     'name', c.name,
                     'join_phrases', json((
                         SELECT json_group_array(ca.join_phrase ORDER BY ca.position)
                         FROM credit_artists ca WHERE ca.credit_id = c.id
                     )),
                     'mbids', json((
                         SELECT json_group_array(a.musicbrainz_id ORDER BY ca.position)
                         FROM credit_artists ca
                         JOIN artists a ON a.id = ca.artist_id
                         WHERE ca.credit_id = c.id
                     ))
                 )
                 FROM credits c
                 JOIN recordings r ON r.id = c.recording_id
                 WHERE c.role = 'artist'
                 ORDER BY r.path",
            )
            .await,
        [
            json!({ "name": "A (feat. B)", "join_phrases": [" (feat. ", ")"], "mbids": ["a-id", "b-id"] }),
            json!({ "name": "C feat. D", "join_phrases": [null, null], "mbids": [null, null] }),
            json!({ "name": "Prince and the Revolution", "join_phrases": [null, null], "mbids": [null, null] }),
        ]
    );
}

/// GIVEN: releases tagged with combined primary/secondary types, uppercase EP,
/// a secondary-only type, and more labels than catalog numbers.
///
/// EXPECTED: only the primary type is kept, and labels pair with catalog
/// numbers by position.
#[laravel::test(app = crate::testing::create)]
async fn primary_release_type_and_uneven_labels(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "a/01",
        &[
            (ItemKey::AlbumTitle, "A"),
            (ItemKey::MusicBrainzReleaseType, "compilation"),
            (ItemKey::MusicBrainzReleaseType, "album"),
            (ItemKey::Label, "Apple Records"),
            (ItemKey::Label, "Parlophone"),
            (ItemKey::CatalogNumber, "PCS 7088"),
        ],
    );
    library.add("b/01", &[(ItemKey::AlbumTitle, "B"), (ItemKey::MusicBrainzReleaseType, "EP")]);
    library.add("c/01", &[(ItemKey::AlbumTitle, "C"), (ItemKey::MusicBrainzReleaseType, "live")]);

    library.scan().await;

    assert_eq!(
        library.release_fields(&["title", "type", "labels"]).await,
        [
            json!({
                "title": "A",
                "type": "album",
                "labels": [
                    { "label": "Apple Records", "catalog_number": "PCS 7088" },
                    { "label": "Parlophone", "catalog_number": null },
                ],
            }),
            json!({ "title": "B", "type": "ep", "labels": [] }),
            json!({ "title": "C", "type": null, "labels": [] }),
        ]
    );
}

/// GIVEN: an untitled file that moves to a new path.
///
/// EXPECTED: it is saved as a new recording and the old row is marked missing,
/// since untitled files have no recording identity.
#[laravel::test(app = crate::testing::create)]
async fn moved_file_without_title_is_new(_app: Application) {
    let mut library = Library::new().await;
    library.add("old/01", &[(ItemKey::AlbumTitle, "Untitled")]);
    library.scan().await;
    let old_id = library.ids().await["old/01"].0;

    library.move_file("old/01", "new/01");
    library.scan().await;

    assert_ne!(library.ids().await["new/01"].0, old_id);
    assert_eq!(library.missing().await, [("old/01".to_owned(), old_id)]);
}

/// GIVEN: a first import and a later scan adding another file.
///
/// EXPECTED: the first import uses the file's creation time for added_at,
/// while files added later use the scan time.
#[laravel::test(app = crate::testing::create)]
async fn added_at_of_new_files(_app: Application) {
    let mut library = Library::new().await;
    library.add("a/01", &[(ItemKey::AlbumTitle, "First"), (ItemKey::TrackTitle, "One")]);
    library.scan().await;

    library.add("b/01", &[(ItemKey::AlbumTitle, "Second"), (ItemKey::TrackTitle, "Two")]);
    library.scan().await;

    let rows = Recording::query().order_by(Recording::path.asc()).get().await.unwrap();
    assert_eq!(rows[0].added_at, Timestamp::UNIX_EPOCH);
    assert!(rows[1].added_at > Timestamp::UNIX_EPOCH);
}

/// GIVEN: a library with MusicBrainz-tagged, tag-only, and untitled releases
/// across several artists, wiped and rescanned from scratch.
///
/// EXPECTED: every artist, release, and recording gets the same UUID after the
/// wipe even when their auto-increment ids change.
#[laravel::test(app = crate::testing::create)]
async fn uuids_survive_a_full_wipe(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "mb/01",
        &[
            (ItemKey::AlbumTitle, "Discovery"),
            (ItemKey::AlbumArtist, "Daft Punk"),
            (ItemKey::TrackTitle, "One More Time"),
            (ItemKey::TrackNumber, "1"),
            (ItemKey::MusicBrainzReleaseId, "mb-release-1"),
            (ItemKey::MusicBrainzTrackId, "mb-track-1"),
        ],
    );
    library.add(
        "tagged/01",
        &[
            (ItemKey::AlbumTitle, "Abbey Road"),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::ReleaseDate, "1969-09-26"),
            (ItemKey::TrackTitle, "Come Together"),
            (ItemKey::TrackNumber, "1/17"),
        ],
    );
    library.add("untagged/01", &[]);
    library.scan().await;

    let before_artists = library.artist_uuids().await;
    let before_recordings = library.uuids().await;

    db::query!("DELETE FROM recordings").statement().await.unwrap();
    db::query!("DELETE FROM releases").statement().await.unwrap();
    db::query!("DELETE FROM artists").statement().await.unwrap();
    library.scan().await;

    assert_eq!(library.artist_uuids().await, before_artists);
    assert_eq!(library.uuids().await, before_recordings);
}

/// GIVEN: a scanned release whose tags are later edited in place and whose
/// file is renamed.
///
/// EXPECTED: the release and recording keep their stored UUIDs.
#[laravel::test(app = crate::testing::create)]
async fn uuids_stay_sticky_across_edits_and_moves(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "album/01",
        &[
            (ItemKey::AlbumTitle, "Abbey Road"),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::TrackTitle, "Come Together"),
            (ItemKey::TrackNumber, "1"),
        ],
    );
    library.scan().await;
    let before = library.uuids().await["album/01"];

    library.add(
        "album/01",
        &[
            (ItemKey::AlbumTitle, "Abbey Road (Remastered)"),
            (ItemKey::AlbumArtist, "The Beatles"),
            (ItemKey::ReleaseDate, "2009-09-09"),
            (ItemKey::MusicBrainzReleaseId, "mb-release-abbey"),
            (ItemKey::TrackTitle, "Come Together"),
            (ItemKey::TrackNumber, "1"),
        ],
    );
    library.scan().await;
    assert_eq!(library.uuids().await["album/01"], before);

    library.move_file("album/01", "renamed/01 Come Together");
    library.scan().await;
    assert_eq!(library.uuids().await["renamed/01 Come Together"], before);
}

/// GIVEN: an artist whose only release is re-tagged to someone else (pruning
/// the artist) and later re-tagged back with different ASCII casing.
///
/// EXPECTED: the artist comes back with the same UUID.
#[laravel::test(app = crate::testing::create)]
async fn artist_uuid_survives_pruning_and_readding(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "a/01",
        &[
            (ItemKey::AlbumTitle, "Homework"),
            (ItemKey::AlbumArtist, "Daft Punk"),
            (ItemKey::TrackTitle, "Da Funk"),
        ],
    );
    library.scan().await;
    let before = library.artist_uuids().await["daft punk"];

    library.add(
        "a/01",
        &[
            (ItemKey::AlbumTitle, "Homework"),
            (ItemKey::AlbumArtist, "Other Artist"),
            (ItemKey::TrackTitle, "Da Funk"),
        ],
    );
    library.scan().await;
    assert!(!library.artist_uuids().await.contains_key("daft punk"));

    library.add(
        "a/01",
        &[
            (ItemKey::AlbumTitle, "Homework"),
            (ItemKey::AlbumArtist, "daft punk"),
            (ItemKey::TrackTitle, "Da Funk"),
        ],
    );
    library.scan().await;
    assert_eq!(library.artist_uuids().await["daft punk"], before);
}

/// GIVEN: two recordings on one release with identical track identity, and a
/// new release whose identity matches an earlier release that kept its sticky
/// UUID after being re-tagged.
///
/// EXPECTED: collisions are disambiguated so every release and recording saves
/// with a distinct UUID.
#[laravel::test(app = crate::testing::create)]
async fn colliding_release_and_recording_uuids_disambiguate(_app: Application) {
    let mut library = Library::new().await;
    library.add(
        "dup/01a",
        &[
            (ItemKey::AlbumTitle, "Original"),
            (ItemKey::AlbumArtist, "Artist"),
            (ItemKey::TrackTitle, "Bonus"),
            (ItemKey::TrackNumber, "1"),
        ],
    );
    library.add(
        "dup/01b",
        &[
            (ItemKey::AlbumTitle, "Original"),
            (ItemKey::AlbumArtist, "Artist"),
            (ItemKey::TrackTitle, "Bonus"),
            (ItemKey::TrackNumber, "1"),
        ],
    );
    library.scan().await;

    let initial = library.uuids().await;
    assert_ne!(initial["dup/01a"].0, initial["dup/01b"].0);
    let sticky_release_uuid = initial["dup/01a"].1;

    // Retag the original release so it keeps sticky_release_uuid under a new title,
    // then add a brand-new release whose identity hashes to sticky_release_uuid.
    for path in ["dup/01a", "dup/01b"] {
        library.add(
            path,
            &[
                (ItemKey::AlbumTitle, "Renamed"),
                (ItemKey::AlbumArtist, "Artist"),
                (ItemKey::TrackTitle, "Bonus"),
                (ItemKey::TrackNumber, "1"),
            ],
        );
    }
    library.add(
        "fresh/01",
        &[
            (ItemKey::AlbumTitle, "Original"),
            (ItemKey::AlbumArtist, "Artist"),
            (ItemKey::TrackTitle, "Fresh"),
            (ItemKey::TrackNumber, "1"),
        ],
    );
    library.scan().await;

    let after = library.uuids().await;
    assert_eq!(after["dup/01a"].1, sticky_release_uuid);
    assert_ne!(after["fresh/01"].1, sticky_release_uuid);
}

#[derive(Clone)]
struct LibraryFile {
    audio: String,
    tags: Vec<(ItemKey, String)>,
    is_unreadable: bool,
    modified_at: Timestamp,
}

impl LibraryFile {
    fn size(&self) -> u64 {
        let tags: usize = self.tags.iter().map(|(_, value)| value.len()).sum();
        u64::try_from(self.audio.len() + tags).unwrap()
    }
}

#[derive(Clone)]
struct MemoryMusicDir {
    files: Arc<BTreeMap<String, LibraryFile>>,
    unreadable_dirs: Arc<BTreeSet<String>>,
    reads: Arc<Mutex<BTreeSet<String>>>,
}

impl Source for MemoryMusicDir {
    fn find_audio_files(&self, _stop: &AtomicBool) -> (Vec<FoundFile>, Vec<Failure>) {
        let failures = self
            .unreadable_dirs
            .iter()
            .map(|dir| Failure { path: PathBuf::from(dir), error: format!("failed to list {dir}") })
            .collect();
        let files = self
            .files
            .iter()
            .map(|(path, file)| FoundFile {
                path: PathBuf::from(path),
                fingerprint: Fingerprint { size: file.size(), modified_at: file.modified_at },
                created_at: Timestamp::UNIX_EPOCH,
            })
            .filter(|file| !self.unreadable_dirs.iter().any(|dir| file.path.starts_with(dir)))
            .collect();
        (files, failures)
    }

    fn read(&self, path: &Path) -> anyhow::Result<Metadata> {
        let file = &self.files[path.to_str().unwrap()];
        self.reads.lock().unwrap().insert(path.to_str().unwrap().to_owned());
        anyhow::ensure!(!file.is_unreadable, "failed to read {}", path.display());

        let items: Vec<(ItemKey, &str)> =
            file.tags.iter().map(|(key, value)| (*key, value.as_str())).collect();
        Ok(Metadata { tags: Tags::of(&items), duration_ms: None })
    }
}

struct Library {
    dir: TempDir,
    disk_extension: Option<&'static str>,
    files: BTreeMap<String, LibraryFile>,
    unreadable_dirs: BTreeSet<String>,
    clock: Timestamp,
}

impl Library {
    async fn new() -> Self {
        Self::create(None).await
    }

    async fn on_disk(extension: &'static str) -> Self {
        Self::create(Some(extension)).await
    }

    async fn create(disk_extension: Option<&'static str>) -> Self {
        // Shown by the test harness when a case fails, to tell the libraries
        // apart.
        println!("{}", disk_extension.unwrap_or("memory"));
        let dir = tempfile::tempdir().unwrap();
        // A test that builds several libraries shares one database, so each starts it empty.
        db::query!(
            "DELETE FROM credit_artists; DELETE FROM credits;
             DELETE FROM recordings; DELETE FROM releases;
             DELETE FROM artists"
        )
        .unprepared()
        .await
        .unwrap();
        fs::create_dir(dir.path().join("music")).unwrap();
        Self {
            dir,
            disk_extension,
            files: BTreeMap::new(),
            unreadable_dirs: BTreeSet::new(),
            clock: Timestamp::UNIX_EPOCH,
        }
    }

    fn music_dir(&self) -> PathBuf {
        self.dir.path().join("music")
    }

    fn extension(&self) -> &'static str {
        self.disk_extension.unwrap_or("flac")
    }

    fn add(&mut self, path: &str, tags: &[(ItemKey, &str)]) {
        self.add_audio(path, "empty", tags);
    }

    fn add_as(&mut self, path: &str, extension: &str, tags: &[(ItemKey, &str)]) {
        self.insert(format!("{path}.{extension}"), "empty", tags);
    }

    fn add_audio(&mut self, path: &str, audio: &str, tags: &[(ItemKey, &str)]) {
        self.insert(self.with_extension(path), audio, tags);
    }

    fn insert(&mut self, path: String, audio: &str, tags: &[(ItemKey, &str)]) {
        let tags = tags.iter().map(|&(key, value)| (key, value.to_owned())).collect();
        let file = LibraryFile {
            audio: audio.to_owned(),
            tags,
            is_unreadable: false,
            modified_at: self.tick(),
        };
        self.files.insert(path, file);
    }

    fn tick(&mut self) -> Timestamp {
        self.clock += SignedDuration::from_secs(1);
        self.clock
    }

    fn remove(&mut self, path: &str) -> LibraryFile {
        self.files.remove(&self.with_extension(path)).unwrap()
    }

    fn restore(&mut self, path: &str, file: LibraryFile) {
        self.files.insert(self.with_extension(path), file);
    }

    fn set_modified_at(&mut self, path: &str, modified_at: Timestamp) {
        self.files.get_mut(&self.with_extension(path)).unwrap().modified_at = modified_at;
    }

    fn modified_at(&self, path: &str) -> Timestamp {
        self.files[&self.with_extension(path)].modified_at
    }

    fn move_file(&mut self, from: &str, to: &str) {
        let file = self.files.remove(&self.with_extension(from)).unwrap();
        self.files.insert(self.with_extension(to), file);
    }

    fn move_dir(&mut self, from: &str, to: &str) {
        let from = format!("{from}/");
        let moved: Vec<String> =
            self.files.keys().filter(|path| path.starts_with(&from)).cloned().collect();
        for path in moved {
            let file = self.files.remove(&path).unwrap();
            self.files.insert(format!("{to}/{}", &path[from.len()..]), file);
        }
    }

    fn make_unreadable(&mut self, path: &str) {
        let path = self.with_extension(path);
        let modified_at = self.tick();
        let file = self.files.get_mut(&path).unwrap();
        file.is_unreadable = true;
        file.modified_at = modified_at;
    }

    fn make_dir_unreadable(&mut self, dir: &str) {
        self.unreadable_dirs.insert(dir.to_owned());
    }

    async fn scan(&self) {
        match self.disk_extension {
            None => {
                self.scan_reading(ScanMode::Incremental).await;
            }
            Some(_) => {
                self.write_files();
                self.scan_files().await;
            }
        }
    }

    async fn scan_reading(&self, mode: ScanMode) -> BTreeSet<String> {
        assert!(self.disk_extension.is_none(), "only tracks in memory tell which ones are read");
        let source = MemoryMusicDir {
            files: Arc::new(self.files.clone()),
            unreadable_dirs: Arc::new(self.unreadable_dirs.clone()),
            reads: Arc::default(),
        };
        let failures = scanner::scan(source.clone(), mode).await.unwrap().failures;
        self.assert_failures(&failures);
        let reads = source.reads.lock().unwrap().clone();
        reads.into_iter().map(|path| self.without_extension(path)).collect()
    }

    async fn scan_writing(&self, mode: ScanMode) -> usize {
        assert!(self.disk_extension.is_none(), "only tracks in memory are scanned this way");
        let source = MemoryMusicDir {
            files: Arc::new(self.files.clone()),
            unreadable_dirs: Arc::new(self.unreadable_dirs.clone()),
            reads: Arc::default(),
        };
        let outcome = scanner::scan(source, mode).await.unwrap();
        self.assert_failures(&outcome.failures);
        outcome.rows_written
    }

    fn write_files(&self) {
        let music_dir = self.music_dir();
        fs::remove_dir_all(&music_dir).unwrap();
        fs::create_dir(&music_dir).unwrap();
        for dir in &self.unreadable_dirs {
            fs::create_dir_all(music_dir.join(dir)).unwrap();
        }
        for (path, file) in &self.files {
            let full_path = music_dir.join(path);
            let extension = full_path.extension().unwrap().to_str().unwrap();
            fs::create_dir_all(full_path.parent().unwrap()).unwrap();
            if file.is_unreadable {
                fs::write(&full_path, b"not audio").unwrap();
                continue;
            }
            fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("fixtures/audio/{}.{extension}", file.audio)),
                &full_path,
            )
            .unwrap();

            tag::write(&full_path, |tag| {
                for (key, value) in &file.tags {
                    tag.push(TagItem::new(*key, ItemValue::Text(value.clone())));
                }
            })
            .unwrap();
        }
    }

    async fn scan_files(&self) {
        self.set_unreadable_dirs_mode(0o000);
        let outcome = scanner::scan(FileSystem::new(self.music_dir()), ScanMode::Incremental).await;
        // Unlocked before anything can fail, so the directories can be deleted.
        self.set_unreadable_dirs_mode(0o755);
        self.assert_failures(&outcome.unwrap().failures);
    }

    fn set_unreadable_dirs_mode(&self, mode: u32) {
        use std::os::unix::fs::PermissionsExt;

        for dir in &self.unreadable_dirs {
            fs::set_permissions(self.music_dir().join(dir), fs::Permissions::from_mode(mode))
                .unwrap();
        }
    }

    fn assert_failures(&self, failures: &[Failure]) {
        let paths: BTreeSet<&Path> =
            failures.iter().map(|failure| failure.path.as_path()).collect();
        let unreadable_files =
            self.files.iter().filter(|(_, file)| file.is_unreadable).map(|(path, _)| path);
        let expected: BTreeSet<&Path> =
            unreadable_files.chain(&self.unreadable_dirs).map(Path::new).collect();
        assert_eq!(paths, expected, "the scan should fail on exactly the unreadable paths");
    }

    async fn releases(&self) -> Vec<Vec<String>> {
        let releases: Vec<Json<Vec<String>>> = db::query!(
            "SELECT json_group_array(path ORDER BY path)
             FROM recordings
             WHERE missing_since IS NULL
             GROUP BY release_id
             ORDER BY min(path)"
        )
        .select_as()
        .await
        .unwrap();

        releases
            .into_iter()
            .map(|Json(paths)| paths.into_iter().map(|path| self.without_extension(path)).collect())
            .collect()
    }

    async fn ids(&self) -> HashMap<String, (i64, i64)> {
        recordings_where(Recording::missing_since.is_null())
            .await
            .into_iter()
            .map(|recording| {
                let path = self.without_extension(recording.path.clone());
                (path, (recording.id, recording.release_id))
            })
            .collect()
    }

    async fn uuids(&self) -> HashMap<String, (Uuid, Uuid)> {
        let releases: HashMap<i64, Uuid> = Release::query()
            .get()
            .await
            .unwrap()
            .into_iter()
            .map(|release| (release.id, release.uuid))
            .collect();
        recordings_where(Recording::missing_since.is_null())
            .await
            .into_iter()
            .map(|recording| {
                let path = self.without_extension(recording.path.clone());
                (path, (recording.uuid, releases[&recording.release_id]))
            })
            .collect()
    }

    async fn artist_uuids(&self) -> HashMap<String, Uuid> {
        Artist::query()
            .get()
            .await
            .unwrap()
            .into_iter()
            .map(|artist| (artist.name.to_ascii_lowercase(), artist.uuid))
            .collect()
    }

    async fn missing(&self) -> Vec<(String, i64)> {
        let mut missing: Vec<(String, i64)> =
            recordings_where(Recording::missing_since.is_not_null())
                .await
                .into_iter()
                .map(|recording| (self.without_extension(recording.path.clone()), recording.id))
                .collect();
        missing.sort();
        missing
    }

    async fn query(&self, sql: &str) -> Vec<Value> {
        let rows: Vec<Json<Value>> = db::default_connection()
            .unwrap()
            .query(AssertSqlSafe(sql.to_owned()))
            .select_as()
            .await
            .unwrap();
        rows.into_iter().map(|Json(row)| row).collect()
    }

    /// The releases as the scanner built them, with only the given fields, in
    /// the order of `releases`.
    async fn release_fields(&self, fields: &[&str]) -> Vec<Value> {
        let ids: Vec<i64> = db::query!(
            "SELECT release_id
             FROM recordings
             WHERE missing_since IS NULL
             GROUP BY release_id
             ORDER BY min(path)"
        )
        .select_as()
        .await
        .unwrap();

        let mut releases = Vec::new();
        for id in ids {
            let release = Release::query()
                .with(Release::credits.with(Credit::artists_in_order()))
                .find_or_fail(id)
                .await
                .unwrap();
            let album_artist =
                release.credits.iter().find(|credit| credit.role == Role::AlbumArtist);
            let built = json!({
                "title": release.title,
                "type": release.release_type,
                "date": release.date,
                "original_date": release.original_date,
                "country": release.country,
                "barcode": release.barcode,
                "genres": release.genres.0,
                "musicbrainz_id": release.musicbrainz_id,
                "musicbrainz_release_group_id": release.musicbrainz_release_group_id,
                "labels": release.labels.0,
                "albumartist": album_artist.map(credit_value),
                "mediums": release.mediums.0,
            });
            releases.push(pick(&built, fields));
        }
        releases
    }

    /// The recordings as the scanner built them, with only the given fields,
    /// in the order of their paths. A credit's field is named after its role.
    async fn recording_fields(&self, fields: &[&str]) -> Vec<Value> {
        let mut recordings = Recording::query()
            .with(Recording::credits.with(Credit::artists_in_order()))
            .get()
            .await
            .unwrap();
        recordings.sort_by(|a, b| a.path.cmp(&b.path));

        recordings
            .iter()
            .map(|recording| {
                let mut built = json!({
                    "path": self.without_extension(recording.path.clone()),
                    "title": recording.title,
                    "position": recording.position,
                    "medium": recording.medium_position,
                    "musicbrainz_track_id": recording.musicbrainz_track_id,
                    "musicbrainz_recording_id": recording.musicbrainz_recording_id,
                });
                for role in Role::of_recordings() {
                    let credit = recording.credits.iter().find(|credit| credit.role == role);
                    let Value::String(role) = json!(role) else { unreachable!() };
                    built[role] = credit.map_or(Value::Null, credit_value);
                }
                pick(&built, fields)
            })
            .collect()
    }

    /// The values of the tag in each file, as stored, in the order of their
    /// paths.
    async fn tag(&self, key: ItemKey) -> Vec<Vec<String>> {
        let rows: Vec<Json<Tags>> = db::query!(
            "SELECT recording_tags.tags
             FROM recordings
             JOIN recording_tags ON recording_tags.recording_id = recordings.id
             ORDER BY recordings.path"
        )
        .select_as()
        .await
        .unwrap();
        rows.iter().map(|Json(tags)| tags.values(key).to_vec()).collect()
    }

    fn with_extension(&self, path: &str) -> String {
        format!("{path}.{}", self.extension())
    }

    fn without_extension(&self, path: String) -> String {
        path.strip_suffix(&format!(".{}", self.extension())).unwrap().to_owned()
    }
}

fn pick(built: &Value, fields: &[&str]) -> Value {
    let picked = fields.iter().map(|&field| {
        let value = built.get(field).unwrap_or_else(|| panic!("no field {field} in {built}"));
        (field.to_owned(), value.clone())
    });
    Value::Object(picked.collect())
}

fn credit_value(credit: &Credit) -> Value {
    let artists: Vec<&str> = credit.artists.iter().map(|artist| artist.name.as_str()).collect();
    json!({ "name": credit.name, "artists": artists })
}

/// A credit as `credit_value` gives it.
fn credit(name: &str, artists: &[&str]) -> Value {
    json!({ "name": name, "artists": artists })
}

/// A credit whose whole text is one artist.
fn solo(name: &str) -> Value {
    credit(name, &[name])
}

async fn recordings_where(condition: Condition) -> Vec<Recording> {
    Recording::query().filter(condition).get().await.unwrap()
}
