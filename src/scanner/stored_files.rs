use std::collections::{HashMap, HashSet};
use std::num::NonZero;
use std::path::Path;

use laravel::time::{SignedDuration, Timestamp};
use lofty::tag::ItemKey;

use crate::scanner::read::ScannedFile;
use crate::scanner::scan::Failure;
use crate::tag::Tags;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub size: u64,
    pub modified_at: Timestamp,
}

const MTIME_PRECISION: SignedDuration = SignedDuration::from_secs(2);

impl Fingerprint {
    pub fn trusted(self, started_at: Timestamp) -> Option<Self> {
        (self.modified_at <= started_at - MTIME_PRECISION).then_some(self)
    }
}

pub struct StoredFile {
    pub id: i64,
    pub path: String,
    pub fingerprint: Option<Fingerprint>,
    pub is_missing: bool,
    pub added_at: Timestamp,
    pub tags: Tags,
    pub duration_ms: Option<NonZero<u64>>,
    pub release_id: i64,
}

pub struct StoredFiles {
    files: Vec<StoredFile>,
    at_paths: HashMap<String, usize>,
}

impl StoredFiles {
    pub fn new(files: Vec<StoredFile>) -> Self {
        let mut at_paths: HashMap<String, usize> = HashMap::with_capacity(files.len());
        for (index, file) in files.iter().enumerate() {
            let current = at_paths.entry(file.path.clone()).or_insert(index);
            if files[*current].is_missing && !file.is_missing {
                *current = index;
            }
        }
        Self { files, at_paths }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn unchanged(&self, path: &str, fingerprint: Fingerprint) -> Option<&StoredFile> {
        self.at_path(path).filter(|stored| stored.fingerprint == Some(fingerprint))
    }

    pub fn match_files<'stored>(
        &'stored self,
        scanned: &[ScannedFile<'stored>],
        failures: &[Failure],
    ) -> Matches<'stored> {
        // A file is under the path of a failure if one of its ancestors, which
        // include the file itself and the music directory, is that path.
        let failed: HashSet<&Path> =
            failures.iter().map(|failure| failure.path.as_path()).collect();
        let is_failed =
            |path: &str| Path::new(path).ancestors().any(|ancestor| failed.contains(ancestor));

        let mut matched_ids = HashSet::with_capacity(scanned.len());
        let mut files: Vec<Option<&StoredFile>> = scanned
            .iter()
            .map(|file| {
                let stored = match file.unchanged() {
                    Some(stored) => Some(stored).filter(|stored| !is_failed(&stored.path))?,
                    None => self.at_path(file.path()).filter(|stored| !is_failed(&stored.path))?,
                };
                matched_ids.insert(stored.id);
                Some(stored)
            })
            .collect();

        let mut stored_by_identity: HashMap<_, Vec<&StoredFile>> = HashMap::new();
        for file in &self.files {
            if !matched_ids.contains(&file.id)
                && !is_failed(&file.path)
                && let Some(identity) = identity(&file.tags)
            {
                stored_by_identity.entry(identity).or_default().push(file);
            }
        }
        let mut moved_by_identity: HashMap<_, Vec<usize>> = HashMap::new();
        for (index, file) in scanned.iter().enumerate() {
            if files[index].is_none()
                && let Some(identity) = identity(file.tags())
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

        let gone = self
            .files
            .iter()
            .filter(|file| {
                !file.is_missing && !is_failed(&file.path) && !matched_ids.contains(&file.id)
            })
            .map(|file| file.id)
            .collect();
        Matches { files, gone }
    }

    fn at_path(&self, path: &str) -> Option<&StoredFile> {
        self.at_paths.get(path).map(|&index| &self.files[index])
    }
}

pub struct Matches<'stored> {
    pub files: Vec<Option<&'stored StoredFile>>,
    pub gone: Vec<i64>,
}

impl<'a> IntoIterator for &'a StoredFiles {
    type Item = &'a StoredFile;
    type IntoIter = std::slice::Iter<'a, StoredFile>;

    fn into_iter(self) -> Self::IntoIter {
        self.files.iter()
    }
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

fn identity(tags: &Tags) -> Option<RecordingIdentity<'_>> {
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
