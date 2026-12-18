use std::collections::{HashMap, HashSet};
use std::path::Path;

use laravel::str::Uuid;
use laravel::time::Timestamp;
use lofty::tag::ItemKey;

use super::Failure;
use super::credit::Credit;
use super::read::ScannedFile;
use super::release::{self, Release, ReleaseFields};
use super::stored_files::{StoredFile, StoredFiles};
use crate::models::Role;
use crate::tag::Tags;
use crate::uuid::{self, UuidHasher};

pub struct Plan<'file> {
    pub gone: Vec<i64>,
    pub releases: Vec<ReleaseToSave<'file>>,
}

impl Plan<'_> {
    pub fn is_empty(&self) -> bool {
        self.gone.is_empty() && self.releases.is_empty()
    }
}

pub struct ReleaseToSave<'file> {
    pub id: Option<i64>,
    pub uuid: Uuid,
    pub added_at: Timestamp,
    pub fields: ReleaseFields<'file>,
    pub recordings: Vec<RecordingToSave<'file>>,
}

pub struct RecordingToSave<'file> {
    pub id: Option<i64>,
    pub scanned: &'file ScannedFile<'file>,
    pub added_at: Timestamp,
    pub fields: RecordingFields<'file>,
}

impl RecordingToSave<'_> {
    pub fn uuid(&self, release_uuid: Uuid) -> Uuid {
        if let Some(musicbrainz_track_id) = self.fields.musicbrainz_track_id {
            return uuid::v8(uuid::RECORDING_MBID, musicbrainz_track_id.as_bytes());
        }
        if self.fields.title.is_some() || self.fields.position.is_some() {
            let mut hasher = UuidHasher::new(uuid::RECORDING);
            hasher.bytes(release_uuid.as_bytes());
            hasher.i64(self.fields.medium);
            hasher.opt_i64(self.fields.position);
            hasher.opt_str(self.fields.title);
            return hasher.finish();
        }
        uuid::v8(uuid::RECORDING_PATH, self.scanned.path().as_bytes())
    }
}

pub struct RecordingFields<'a> {
    pub medium: i64,
    pub position: Option<i64>,
    pub title: Option<&'a str>,
    pub musicbrainz_track_id: Option<&'a str>,
    pub musicbrainz_recording_id: Option<&'a str>,
    pub credits: Vec<(Role, Credit<'a>)>,
}

impl<'a> RecordingFields<'a> {
    fn read(tags: &'a Tags) -> Self {
        let credits = Role::of_recordings()
            .filter_map(|role| Some((role, Credit::read(tags, role)?)))
            .collect();
        Self {
            medium: tags.medium(),
            position: tags.number(ItemKey::TrackNumber),
            title: tags.text(ItemKey::TrackTitle),
            musicbrainz_track_id: tags.text(ItemKey::MusicBrainzTrackId),
            musicbrainz_recording_id: tags.text(ItemKey::MusicBrainzRecordingId),
            credits,
        }
    }
}

struct PlannedFile<'file> {
    scanned: &'file ScannedFile<'file>,
    id: Option<i64>,
    added_at: Timestamp,
    previous_release_id: Option<i64>,
    is_saved: bool,
}

fn file_is_saved(stored: &StoredFile, scanned: &ScannedFile<'_>) -> bool {
    if scanned.unchanged().is_some() {
        return !stored.is_missing;
    }
    stored.path == scanned.path()
        && !stored.is_missing
        && stored.fingerprint == scanned.fingerprint()
        && stored.duration_ms == scanned.duration_ms()
        && &stored.tags == scanned.tags()
}

impl PlannedFile<'_> {
    // A recording is made from its file's tags, so it is saved when its file
    // is, on the same release.
    fn is_saved_on(&self, release_id: Option<i64>) -> bool {
        release_id.is_some() && self.previous_release_id == release_id && self.is_saved
    }
}

pub fn plan<'file>(
    scanned: &'file [ScannedFile<'file>],
    stored: &'file StoredFiles,
    failures: &[Failure],
    now: Timestamp,
) -> Plan<'file> {
    // Every file is new on the first import, so when it was added is guessed
    // from the file itself.
    let first_import = stored.is_empty();
    let Matches { files: matches, gone } = match_files(stored, scanned, failures);

    let planned: Vec<PlannedFile<'file>> = scanned
        .iter()
        .zip(matches)
        .map(|(scanned, file)| {
            let added_at = match file {
                Some(file) => file.added_at,
                None if first_import => scanned.created_at(),
                None => now,
            };
            PlannedFile {
                scanned,
                id: file.map(|file| file.id),
                added_at,
                previous_release_id: file.map(|file| file.release_id),
                is_saved: file.is_some_and(|file| file_is_saved(file, scanned)),
            }
        })
        .collect();
    let releases = release::group(scanned);
    let kept_ids = kept_release_ids(&releases, &planned);
    let mut present_files: HashMap<i64, usize> = HashMap::new();
    for file in stored.into_iter().filter(|file| !file.is_missing) {
        *present_files.entry(file.release_id).or_default() += 1;
    }

    let mut plan = Plan { gone, releases: Vec::new() };
    for (release, kept_id) in releases.into_iter().zip(kept_ids) {
        // Made of present files of the kept release, and as many as it had,
        // so of the same files.
        let is_saved = kept_id.is_some_and(|id| {
            release.files.iter().all(|&index| planned[index].is_saved_on(kept_id))
                && present_files.get(&id) == Some(&release.files.len())
        });
        if is_saved {
            continue;
        }

        let uuid = release.uuid();
        let Release { files, fields, .. } = release;
        let recordings = files
            .iter()
            .map(|&index| &planned[index])
            .filter(|file| !file.is_saved_on(kept_id))
            .map(|file| RecordingToSave {
                id: file.id,
                scanned: file.scanned,
                added_at: file.added_at,
                fields: RecordingFields::read(file.scanned.tags()),
            })
            .collect();
        let added_at = files
            .iter()
            .map(|&index| planned[index].added_at)
            .min()
            .unwrap_or_else(|| unreachable!("a release is made of at least one file"));
        plan.releases.push(ReleaseToSave { id: kept_id, uuid, added_at, fields, recordings });
    }
    plan
}

struct Matches<'stored> {
    files: Vec<Option<&'stored StoredFile>>,
    gone: Vec<i64>,
}

fn match_files<'stored>(
    stored: &'stored StoredFiles,
    scanned: &[ScannedFile<'stored>],
    failures: &[Failure],
) -> Matches<'stored> {
    // A file is under the path of a failure if one of its ancestors, which
    // include the file itself and the music directory, is that path.
    let failed: HashSet<&Path> = failures.iter().map(|failure| failure.path.as_path()).collect();
    let is_failed =
        |path: &str| Path::new(path).ancestors().any(|ancestor| failed.contains(ancestor));

    let mut matched_ids = HashSet::with_capacity(scanned.len());
    let mut files: Vec<Option<&StoredFile>> = scanned
        .iter()
        .map(|file| {
            let stored = match file.unchanged() {
                Some(stored) => Some(stored).filter(|stored| !is_failed(&stored.path))?,
                None => stored.at_path(file.path()).filter(|stored| !is_failed(&stored.path))?,
            };
            matched_ids.insert(stored.id);
            Some(stored)
        })
        .collect();

    let mut stored_by_identity: HashMap<_, Vec<&StoredFile>> = HashMap::new();
    for file in stored {
        if !matched_ids.contains(&file.id)
            && !is_failed(&file.path)
            && let Some(identity) = recording_identity(&file.tags)
        {
            stored_by_identity.entry(identity).or_default().push(file);
        }
    }
    let mut moved_by_identity: HashMap<_, Vec<usize>> = HashMap::new();
    for (index, file) in scanned.iter().enumerate() {
        if files[index].is_none()
            && let Some(identity) = recording_identity(file.tags())
        {
            moved_by_identity.entry(identity).or_default().push(index);
        }
    }
    for (identity, moved) in moved_by_identity {
        let stored = stored_by_identity.get(&identity).map_or(&[][..], Vec::as_slice);
        if let ([index], [file]) = (moved.as_slice(), stored) {
            files[*index] = Some(*file);
            matched_ids.insert(file.id);
        }
    }

    let gone = stored
        .into_iter()
        .filter(|file| {
            !file.is_missing && !is_failed(&file.path) && !matched_ids.contains(&file.id)
        })
        .map(|file| file.id)
        .collect();
    Matches { files, gone }
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct RecordingIdentity<'a> {
    title: &'a str,
    artist: Option<&'a str>,
    album: Option<&'a str>,
    album_artist: Option<&'a str>,
    disc_number: Option<i64>,
    track_number: Option<i64>,
    musicbrainz_track_id: Option<&'a str>,
}

fn recording_identity(tags: &Tags) -> Option<RecordingIdentity<'_>> {
    Some(RecordingIdentity {
        title: tags.text(ItemKey::TrackTitle)?,
        artist: tags.text(ItemKey::TrackArtist),
        album: tags.text(ItemKey::AlbumTitle),
        album_artist: tags.text(ItemKey::AlbumArtist),
        disc_number: tags.number(ItemKey::DiscNumber),
        track_number: tags.number(ItemKey::TrackNumber),
        musicbrainz_track_id: tags.text(ItemKey::MusicBrainzTrackId),
    })
}

fn kept_release_ids(releases: &[Release<'_>], planned: &[PlannedFile<'_>]) -> Vec<Option<i64>> {
    let counts: Vec<HashMap<i64, usize>> = releases
        .iter()
        .map(|release| {
            let mut counts = HashMap::new();
            for id in release.files.iter().filter_map(|&index| planned[index].previous_release_id) {
                *counts.entry(id).or_default() += 1;
            }
            counts
        })
        .collect();
    let mut holders: HashMap<i64, Vec<(usize, usize)>> = HashMap::new();
    for (index, counts) in counts.iter().enumerate() {
        for (&id, &count) in counts {
            holders.entry(id).or_default().push((index, count));
        }
    }

    counts
        .iter()
        .enumerate()
        .map(|(index, counts)| {
            let id = unique_max(counts.iter().map(|(&id, &count)| (id, count)))?;
            (unique_max(holders[&id].iter().copied())? == index).then_some(id)
        })
        .collect()
}

fn unique_max<K: Copy>(counts: impl Iterator<Item = (K, usize)>) -> Option<K> {
    let mut best: Option<(K, usize)> = None;
    let mut tied = false;
    for (key, count) in counts {
        match best {
            Some((_, highest)) if count < highest => {}
            Some((_, highest)) if count == highest => tied = true,
            _ => {
                best = Some((key, count));
                tied = false;
            }
        }
    }
    (!tied).then(|| best.map(|(key, _)| key)).flatten()
}
