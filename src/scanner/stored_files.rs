use std::collections::HashMap;
use std::num::NonZero;

use laravel::time::{SignedDuration, Timestamp};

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

    pub fn at_path(&self, path: &str) -> Option<&StoredFile> {
        self.at_paths.get(path).map(|&index| &self.files[index])
    }
}

impl<'a> IntoIterator for &'a StoredFiles {
    type Item = &'a StoredFile;
    type IntoIter = std::slice::Iter<'a, StoredFile>;

    fn into_iter(self) -> Self::IntoIter {
        self.files.iter()
    }
}
