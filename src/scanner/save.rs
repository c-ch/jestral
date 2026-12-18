use std::num::NonZero;

use laravel::db::{self, Json};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{Artist, Release, Role};
use crate::scanner::credit::Credit;
use crate::scanner::plan::{Plan, RecordingToSave, ReleaseToSave};
use crate::scanner::stored_files::{Fingerprint, StoredFile, StoredFiles};
use crate::tag::Tags;
use crate::uuid;

#[derive(db::FromRow)]
struct StoredRow {
    id: i64,
    path: String,
    size: Option<i64>,
    modified_at: Option<String>,
    duration_ms: Option<i64>,
    missing_since: Option<Timestamp>,
    added_at: Timestamp,
    tags: Json<Tags>,
    release_id: i64,
}

pub async fn load() -> laravel::Result<StoredFiles> {
    let rows: Vec<StoredRow> = db::query!(
        "SELECT recordings.id, recordings.path, recordings.size, recordings.modified_at,
             recordings.duration_ms, recordings.missing_since, recordings.added_at,
             coalesce(recording_tags.tags, '{{}}') AS tags, recordings.release_id
         FROM recordings
         LEFT JOIN recording_tags ON recording_tags.recording_id = recordings.id
         ORDER BY recordings.id"
    )
    .select_as()
    .await?;

    let files: Vec<StoredFile> = rows
        .into_iter()
        .map(|row| {
            let Json(tags) = row.tags;
            Ok(StoredFile {
                id: row.id,
                path: row.path,
                fingerprint: fingerprint(row.size, row.modified_at)?,
                is_missing: row.missing_since.is_some(),
                added_at: row.added_at,
                tags,
                duration_ms: duration_ms(row.duration_ms)?,
                release_id: row.release_id,
            })
        })
        .collect::<laravel::Result<_>>()?;
    Ok(StoredFiles::new(files))
}

fn fingerprint(
    size: Option<i64>,
    modified_at: Option<String>,
) -> laravel::Result<Option<Fingerprint>> {
    let (Some(size), Some(modified_at)) = (size, modified_at) else {
        return Ok(None);
    };
    Ok(Some(Fingerprint { size: u64::try_from(size)?, modified_at: modified_at.parse()? }))
}

fn duration_ms(duration_ms: Option<i64>) -> laravel::Result<Option<NonZero<u64>>> {
    Ok(duration_ms.map(u64::try_from).transpose()?.and_then(NonZero::new))
}

pub async fn write(plan: &Plan<'_>, now: Timestamp) -> laravel::Result<usize> {
    if plan.is_empty() {
        return Ok(0);
    }
    db::transaction(async |_| {
        mark_missing(&plan.gone, now).await?;
        vacate_rewritten_paths(plan, now).await?;

        let cover_version = now.as_microsecond();
        let mut saved_releases = Vec::with_capacity(plan.releases.len());
        let mut saved_recordings = Vec::new();
        for release in &plan.releases {
            let (release_id, release_uuid) = save_release(release, cover_version).await?;
            saved_releases.push((release_id, release.fields.album_artist.as_ref()));
            for recording in &release.recordings {
                let recording_id = save_recording(recording, release_id, release_uuid).await?;
                saved_recordings.push((recording_id, recording.fields.credits.as_slice()));
            }
        }
        save_credits(&saved_releases, &saved_recordings).await?;

        // Only rewriting a recording or a release can take away the last
        // reference to a release or artist.
        if !saved_releases.is_empty() || !saved_recordings.is_empty() {
            delete_unreferenced().await?;
        }
        Ok(saved_releases.len() + saved_recordings.len())
    })
    .await
}

async fn mark_missing(ids: &[i64], now: Timestamp) -> laravel::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids = Json(ids);
    db::query!(
        "UPDATE recordings SET missing_since = {now}
         WHERE id IN (SELECT value FROM json_each({ids}))"
    )
    .statement()
    .await?;
    Ok(())
}

// Rewritten rows drop out of the partial unique index on present paths before
// being updated, so files that swapped paths don't collide.
async fn vacate_rewritten_paths(plan: &Plan<'_>, now: Timestamp) -> laravel::Result<()> {
    let ids: Vec<i64> = plan
        .releases
        .iter()
        .flat_map(|release| release.recordings.iter())
        .filter_map(|recording| recording.id)
        .collect();
    mark_missing(&ids, now).await
}

async fn save_release(
    release: &ReleaseToSave<'_>,
    cover_version: i64,
) -> laravel::Result<(i64, Uuid)> {
    let fields = &release.fields;
    let title = fields.title;
    let release_type = fields.release_type;
    let original_date = fields.original_date;
    let date = fields.date;
    let country = fields.country;
    let barcode = fields.barcode;
    let musicbrainz_id = fields.musicbrainz_id;
    let musicbrainz_release_group_id = fields.musicbrainz_release_group_id;

    if let Some(id) = release.id {
        let labels = Json(&fields.labels);
        let mediums = Json(&fields.mediums);
        let genres = Json(&fields.genres);
        // A release keeps when it was created and its uuid.
        let uuid = db::query!(
            "UPDATE releases
             SET title = {title}, type = {release_type}, original_date = {original_date},
                 date = {date}, country = {country}, barcode = {barcode},
                 labels = {labels}, mediums = {mediums}, genres = {genres},
                 musicbrainz_id = {musicbrainz_id},
                 musicbrainz_release_group_id = {musicbrainz_release_group_id},
                 cover_version = {cover_version},
                 cover_hash = NULL
             WHERE id = {id}
             RETURNING uuid"
        )
        .scalar::<Uuid>()
        .await?
        .unwrap_or_else(|| unreachable!("UPDATE RETURNING uuid yields a row"));
        return Ok((id, uuid));
    }

    let added_at = release.added_at;
    for attempt in 0_u64.. {
        let uuid = candidate_uuid(release.uuid, attempt);
        let labels = Json(&fields.labels);
        let mediums = Json(&fields.mediums);
        let genres = Json(&fields.genres);
        let inserted = db::query!(
            "INSERT INTO releases (
                 uuid, title, type, original_date, date, country, barcode,
                 labels, mediums, genres, musicbrainz_id,
                 musicbrainz_release_group_id, added_at, cover_version
             )
             VALUES (
                 {uuid}, {title}, {release_type}, {original_date}, {date}, {country}, {barcode},
                 {labels}, {mediums}, {genres}, {musicbrainz_id},
                 {musicbrainz_release_group_id}, {added_at}, {cover_version}
             )
             RETURNING id"
        )
        .scalar::<i64>()
        .await;
        match inserted {
            Ok(id) => {
                let id = id.unwrap_or_else(|| unreachable!("INSERT RETURNING id yields a row"));
                return Ok((id, uuid));
            }
            Err(error) if db::is_unique_violation(&error) => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!("u64 attempts never exhaust")
}

async fn save_recording(
    recording: &RecordingToSave<'_>,
    release_id: i64,
    release_uuid: Uuid,
) -> laravel::Result<i64> {
    let scanned = recording.scanned;
    let fields = &recording.fields;
    let path = scanned.path();
    let size =
        scanned.fingerprint().map(|fingerprint| i64::try_from(fingerprint.size)).transpose()?;
    let modified_at = scanned.fingerprint().map(|fingerprint| fingerprint.modified_at.to_string());
    let modified_at = modified_at.as_deref();
    let duration_ms =
        scanned.duration_ms().map(|duration_ms| i64::try_from(duration_ms.get())).transpose()?;
    let medium_position = fields.medium;
    let position = fields.position;
    let title = fields.title;
    let musicbrainz_track_id = fields.musicbrainz_track_id;
    let musicbrainz_recording_id = fields.musicbrainz_recording_id;

    if let Some(id) = recording.id {
        let tags = Json(scanned.tags());
        // A recording keeps when it was added and its uuid.
        db::query!(
            "UPDATE recordings
             SET path = {path}, size = {size}, modified_at = {modified_at},
                 duration_ms = {duration_ms}, missing_since = NULL,
                 release_id = {release_id}, medium_position = {medium_position},
                 position = {position}, title = {title},
                 musicbrainz_track_id = {musicbrainz_track_id},
                 musicbrainz_recording_id = {musicbrainz_recording_id}
             WHERE id = {id}"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO recording_tags (recording_id, tags)
             VALUES ({id}, {tags})
             ON CONFLICT (recording_id) DO UPDATE SET tags = excluded.tags"
        )
        .insert()
        .await?;
        return Ok(id);
    }

    let added_at = recording.added_at;
    let base_uuid = recording.uuid(release_uuid);
    for attempt in 0_u64.. {
        let uuid = candidate_uuid(base_uuid, attempt);
        let inserted = db::query!(
            "INSERT INTO recordings (
                 uuid, path, size, modified_at, duration_ms, missing_since, added_at,
                 release_id, medium_position, position, title,
                 musicbrainz_track_id, musicbrainz_recording_id
             )
             VALUES (
                 {uuid}, {path}, {size}, {modified_at}, {duration_ms}, NULL, {added_at},
                 {release_id}, {medium_position}, {position}, {title},
                 {musicbrainz_track_id}, {musicbrainz_recording_id}
             )
             RETURNING id"
        )
        .scalar::<i64>()
        .await;
        match inserted {
            Ok(id) => {
                let id = id.unwrap_or_else(|| unreachable!("INSERT RETURNING id yields a row"));
                let tags = Json(scanned.tags());
                db::query!("INSERT INTO recording_tags (recording_id, tags) VALUES ({id}, {tags})")
                    .insert()
                    .await?;
                return Ok(id);
            }
            Err(error)
                if db::is_unique_violation(&error) && recording_uuid_exists(uuid).await? =>
            {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("u64 attempts never exhaust")
}

fn candidate_uuid(base: Uuid, attempt: u64) -> Uuid {
    if attempt == 0 { base } else { uuid::disambiguate(base, attempt) }
}

async fn recording_uuid_exists(uuid: Uuid) -> laravel::Result<bool> {
    let exists: Option<i64> =
        db::query!("SELECT 1 FROM recordings WHERE uuid = {uuid}").scalar().await?;
    Ok(exists.is_some())
}

const CREDIT_BATCH_SIZE: usize = 2_000;

#[derive(Serialize)]
struct ArtistRow<'a> {
    uuid: Uuid,
    name: &'a str,
    join_phrase: Option<&'a str>,
    musicbrainz_id: Option<&'a str>,
}

#[derive(Serialize)]
struct CreditRow<'a> {
    release_id: Option<i64>,
    recording_id: Option<i64>,
    role: Role,
    name: &'a str,
    sort_name: Option<&'a str>,
    artists: Vec<ArtistRow<'a>>,
}

impl<'a> CreditRow<'a> {
    fn new(
        release_id: Option<i64>,
        recording_id: Option<i64>,
        role: Role,
        credit: &'a Credit<'a>,
    ) -> Self {
        let artists = credit
            .artists
            .iter()
            .map(|artist| ArtistRow {
                uuid: Artist::uuid_for(artist.name),
                name: artist.name,
                join_phrase: artist.join_phrase.as_deref(),
                musicbrainz_id: artist.musicbrainz_id,
            })
            .collect();
        Self {
            release_id,
            recording_id,
            role,
            name: &credit.name,
            sort_name: credit.sort_name,
            artists,
        }
    }
}

/// Replaces the credits of the saved releases and recordings, and saves their
/// artists.
async fn save_credits<'a, 'file>(
    releases: &[(i64, Option<&'a Credit<'file>>)],
    recordings: &[(i64, &'a [(Role, Credit<'file>)])],
) -> laravel::Result<()> {
    save_credits_in_batches(releases, recordings, CREDIT_BATCH_SIZE).await
}

async fn save_credits_in_batches<'a, 'file>(
    releases: &[(i64, Option<&'a Credit<'file>>)],
    recordings: &[(i64, &'a [(Role, Credit<'file>)])],
    batch_size: usize,
) -> laravel::Result<()> {
    if releases.is_empty() && recordings.is_empty() {
        return Ok(());
    }

    let release_ids: Vec<i64> = releases.iter().map(|&(id, _)| id).collect();
    for ids in release_ids.chunks(batch_size) {
        let ids = Json(ids);
        db::query!("DELETE FROM credits WHERE release_id IN (SELECT value FROM json_each({ids}))")
            .statement()
            .await?;
    }
    let recording_ids: Vec<i64> = recordings.iter().map(|&(id, _)| id).collect();
    for ids in recording_ids.chunks(batch_size) {
        let ids = Json(ids);
        db::query!(
            "DELETE FROM credits WHERE recording_id IN (SELECT value FROM json_each({ids}))"
        )
        .statement()
        .await?;
    }

    let release_credits = releases.iter().filter_map(|&(release_id, credit)| {
        Some(CreditRow::new(Some(release_id), None, Role::AlbumArtist, credit?))
    });
    let recording_credits = recordings.iter().flat_map(|&(recording_id, credits)| {
        credits
            .iter()
            .map(move |(role, credit)| CreditRow::new(None, Some(recording_id), *role, credit))
    });
    let rows: Vec<CreditRow<'a>> = release_credits.chain(recording_credits).collect();

    for chunk in rows.chunks(batch_size) {
        let rows = Json(chunk);
        db::query!(
            "INSERT INTO credits (release_id, recording_id, role, name, sort_name)
             SELECT value ->> 'release_id', value ->> 'recording_id',
                 value ->> 'role', value ->> 'name', value ->> 'sort_name'
             FROM json_each({rows})"
        )
        .insert()
        .await?;
        // WHERE true tells the parser ON CONFLICT isn't part of the SELECT.
        db::query!(
            "INSERT INTO artists (uuid, name, musicbrainz_id)
             SELECT artist.value ->> 'uuid', artist.value ->> 'name',
                 artist.value ->> 'musicbrainz_id'
             FROM json_each({rows}) AS credit, json_each(credit.value, '$.artists') AS artist
             WHERE true
             ON CONFLICT (name) DO UPDATE
             SET musicbrainz_id = coalesce(artists.musicbrainz_id, excluded.musicbrainz_id)"
        )
        .insert()
        .await?;
        // Matches the artist by name ignoring case, as artists.name is NOCASE.
        db::query!(
            "INSERT INTO credit_artists (credit_id, position, artist_id, join_phrase)
             SELECT credits.id, artist.key, artists.id, artist.value ->> 'join_phrase'
             FROM json_each({rows}) AS credit, json_each(credit.value, '$.artists') AS artist
             JOIN credits ON credits.role = credit.value ->> 'role'
                 AND (credits.release_id = credit.value ->> 'release_id'
                      OR credits.recording_id = credit.value ->> 'recording_id')
             JOIN artists ON artists.name = artist.value ->> 'name'"
        )
        .insert()
        .await?;
    }
    Ok(())
}

async fn delete_unreferenced() -> laravel::Result<()> {
    Release::query().doesnt_have(Release::recordings).delete().await?;
    Artist::query().doesnt_have(Artist::credits).delete().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use laravel::Application;
    use lofty::tag::ItemKey;

    use super::*;
    use crate::scanner::plan;
    use crate::scanner::read::ScannedFile;

    /// GIVEN: a file with a fingerprint, a duration and tags with several
    /// values and in other scripts, saved by a scan.
    ///
    /// EXPECTED: the stored file loaded back has what was saved, so a scan
    /// that doesn't read the file again loses nothing.
    #[laravel::test(app = crate::testing::create)]
    async fn stored_file_round_trips(_app: Application) {
        let tags = || {
            Tags::of(&[
                (ItemKey::TrackTitle, "Jóga"),
                (ItemKey::TrackArtist, "Björk"),
                (ItemKey::Genre, "Electronic"),
                (ItemKey::Genre, "Trip Hop"),
                (ItemKey::TrackNumber, "2/10"),
                (ItemKey::Comment, "\"quoted\" and\non two lines"),
            ])
        };
        let fingerprint = Fingerprint {
            size: 1234,
            modified_at: "2020-01-01T00:00:00.123456789Z".parse().unwrap(),
        };
        let scanned = [ScannedFile::Read {
            path: "1.flac".to_owned(),
            created_at: Timestamp::UNIX_EPOCH,
            fingerprint: Some(fingerprint),
            tags: tags(),
            duration_ms: NonZero::new(183_000),
        }];

        let stored = load().await.unwrap();
        let plan = plan::plan(&scanned, &stored, &[], Timestamp::UNIX_EPOCH);
        write(&plan, Timestamp::UNIX_EPOCH).await.unwrap();

        let stored = load().await.unwrap();
        let stored: Vec<&StoredFile> = stored.into_iter().collect();
        let [stored] = stored[..] else { panic!("expected one stored file") };
        assert_eq!(stored.path, "1.flac");
        assert_eq!(stored.fingerprint, Some(fingerprint));
        assert_eq!(stored.tags, tags());
        assert_eq!(stored.duration_ms, NonZero::new(183_000));
    }

    /// GIVEN: more releases and recordings than one credit batch, sharing
    /// artists across batches (some with a MusicBrainz ID only in a later
    /// batch), then re-saved with changed credits.
    ///
    /// EXPECTED: every batch's credits and artist links are persisted, shared
    /// artists are deduplicated with their MusicBrainz ID kept, and re-saving
    /// replaces credits across all batches.
    #[laravel::test(app = crate::testing::create)]
    async fn save_credits_handles_multiple_batches(_app: Application) {
        use crate::scanner::credit::CreditedArtist;

        let scanned: Vec<ScannedFile> = (1..=3)
            .map(|n| ScannedFile::Read {
                path: format!("{n}.flac"),
                created_at: Timestamp::UNIX_EPOCH,
                fingerprint: None,
                tags: Tags::of(&[
                    (ItemKey::AlbumTitle, &format!("Album {n}")),
                    (ItemKey::TrackTitle, &format!("Track {n}")),
                ]),
                duration_ms: None,
            })
            .collect();

        let stored = load().await.unwrap();
        let plan = plan::plan(&scanned, &stored, &[], Timestamp::UNIX_EPOCH);
        write(&plan, Timestamp::UNIX_EPOCH).await.unwrap();

        let stored = load().await.unwrap();
        let stored: Vec<&StoredFile> = stored.into_iter().collect();
        let release_ids: Vec<i64> = stored.iter().map(|file| file.release_id).collect();
        let recording_ids: Vec<i64> = stored.iter().map(|file| file.id).collect();

        fn credit<'a>(name: &str, artists: Vec<CreditedArtist<'a>>) -> Credit<'a> {
            Credit { name: name.to_owned(), artists, sort_name: None }
        }
        fn artist<'a>(
            name: &'a str,
            join_phrase: Option<&str>,
            musicbrainz_id: Option<&'a str>,
        ) -> CreditedArtist<'a> {
            CreditedArtist { name, join_phrase: join_phrase.map(str::to_owned), musicbrainz_id }
        }

        let rel_a = credit("Alpha", vec![artist("Alpha", None, None)]);
        let rel_b = credit("Beta", vec![artist("Beta", None, Some("mbid-beta"))]);
        let rel_c = credit("Alpha", vec![artist("Alpha", None, Some("mbid-alpha"))]);

        let rec_1 = vec![(Role::Artist, credit("Beta", vec![artist("beta", None, None)]))];
        let rec_2 = vec![(
            Role::Artist,
            credit(
                "Alpha feat. Gamma",
                vec![artist("Alpha", Some(" feat. "), None), artist("Gamma", Some(""), None)],
            ),
        )];
        let rec_3 = vec![(Role::Composer, credit("Gamma", vec![artist("Gamma", None, None)]))];

        save_credits_in_batches(
            &[
                (release_ids[0], Some(&rel_a)),
                (release_ids[1], Some(&rel_b)),
                (release_ids[2], Some(&rel_c)),
            ],
            &[
                (recording_ids[0], rec_1.as_slice()),
                (recording_ids[1], rec_2.as_slice()),
                (recording_ids[2], rec_3.as_slice()),
            ],
            2,
        )
        .await
        .unwrap();

        let artists: Vec<(String, Option<String>)> =
            db::query!("SELECT name, musicbrainz_id FROM artists ORDER BY name")
                .select_as()
                .await
                .unwrap();
        assert_eq!(
            artists,
            [
                ("Alpha".to_owned(), Some("mbid-alpha".to_owned())),
                ("Beta".to_owned(), Some("mbid-beta".to_owned())),
                ("Gamma".to_owned(), None),
            ]
        );

        let links: Vec<(String, i64, String, Option<String>)> = db::query!(
            "SELECT credits.role, credit_artists.position, artists.name, credit_artists.join_phrase
             FROM credit_artists
             JOIN credits ON credits.id = credit_artists.credit_id
             JOIN artists ON artists.id = credit_artists.artist_id
             ORDER BY credits.release_id NULLS LAST, credits.recording_id NULLS LAST,
                 credits.role, credit_artists.position"
        )
        .select_as()
        .await
        .unwrap();
        assert_eq!(
            links,
            [
                ("albumartist".to_owned(), 0, "Alpha".to_owned(), None),
                ("albumartist".to_owned(), 0, "Beta".to_owned(), None),
                ("albumartist".to_owned(), 0, "Alpha".to_owned(), None),
                ("artist".to_owned(), 0, "Beta".to_owned(), None),
                ("artist".to_owned(), 0, "Alpha".to_owned(), Some(" feat. ".to_owned())),
                ("artist".to_owned(), 1, "Gamma".to_owned(), Some(String::new())),
                ("composer".to_owned(), 0, "Gamma".to_owned(), None),
            ]
        );

        // Re-saving replaces credits across multiple delete batches too.
        let replacement = credit("Delta", vec![artist("Delta", None, None)]);
        save_credits_in_batches(
            &[(release_ids[0], None), (release_ids[1], None), (release_ids[2], Some(&replacement))],
            &[(recording_ids[0], &[]), (recording_ids[1], &[]), (recording_ids[2], &[])],
            2,
        )
        .await
        .unwrap();

        let remaining: Vec<(Option<i64>, Option<i64>, String)> =
            db::query!("SELECT release_id, recording_id, name FROM credits")
                .select_as()
                .await
                .unwrap();
        assert_eq!(remaining, [(Some(release_ids[2]), None, "Delta".to_owned())]);
    }
}
