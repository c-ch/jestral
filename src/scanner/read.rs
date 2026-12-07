use std::any::Any;
use std::num::NonZero;
use std::panic::{self, AssertUnwindSafe};

use anyhow::anyhow;
use laravel::task;
use laravel::time::Timestamp;

use crate::scanner::scan::{self, Failure, FoundFile, ScanMode, Source};
use crate::scanner::stored_files::{Fingerprint, StoredFile, StoredFiles};
use crate::tag::{Metadata, Tags};

pub enum ScannedFile<'stored> {
    Unchanged {
        stored: &'stored StoredFile,
        created_at: Timestamp,
    },
    Read {
        path: String,
        created_at: Timestamp,
        fingerprint: Option<Fingerprint>,
        tags: Tags,
        duration_ms: Option<NonZero<u64>>,
    },
}

impl<'stored> ScannedFile<'stored> {
    pub fn path(&self) -> &str {
        match self {
            Self::Unchanged { stored, .. } => &stored.path,
            Self::Read { path, .. } => path,
        }
    }

    pub fn created_at(&self) -> Timestamp {
        match self {
            Self::Unchanged { created_at, .. } | Self::Read { created_at, .. } => *created_at,
        }
    }

    pub fn fingerprint(&self) -> Option<Fingerprint> {
        match self {
            Self::Unchanged { stored, .. } => stored.fingerprint,
            Self::Read { fingerprint, .. } => *fingerprint,
        }
    }

    pub fn tags(&self) -> &Tags {
        match self {
            Self::Unchanged { stored, .. } => &stored.tags,
            Self::Read { tags, .. } => tags,
        }
    }

    pub fn duration_ms(&self) -> Option<NonZero<u64>> {
        match self {
            Self::Unchanged { stored, .. } => stored.duration_ms,
            Self::Read { duration_ms, .. } => *duration_ms,
        }
    }

    pub fn unchanged(&self) -> Option<&'stored StoredFile> {
        match self {
            Self::Unchanged { stored, .. } => Some(stored),
            Self::Read { .. } => None,
        }
    }
}

pub async fn files<'stored>(
    source: &impl Source,
    found: Vec<FoundFile>,
    stored: &'stored StoredFiles,
    mode: ScanMode,
    started_at: Timestamp,
) -> (Vec<ScannedFile<'stored>>, Vec<Failure>) {
    let mut scanned = Vec::with_capacity(found.len());
    let mut failures = Vec::new();
    let mut to_read = Vec::new();
    for found in found {
        // The library keeps paths as text.
        let Some(path) = found.path.to_str() else {
            let error = format!("{} is not valid UTF-8", found.path.display());
            failures.push(Failure { path: found.path, error });
            continue;
        };
        let unchanged = match mode {
            ScanMode::Incremental => unchanged_file(path, &found, stored),
            ScanMode::Full => None,
        };
        match unchanged {
            Some(file) => scanned.push(file),
            None => to_read.push((path.to_owned(), found)),
        }
    }
    let reads = task::map(to_read, scan::parallelism(), async |(path, found)| {
        let source = source.clone();
        task::spawn_blocking(move || read_file(&source, path, found, started_at)).await
    })
    .await
    .expect("reads catch their panics and aren't cancelled");
    for read in reads {
        match read {
            Ok(file) => scanned.push(file),
            Err(failure) => failures.push(failure),
        }
    }

    // Reads finish in any order, but what a scan saves doesn't depend on it.
    scanned.sort_by(|a, b| a.path().cmp(b.path()));
    (scanned, failures)
}

fn unchanged_file<'stored>(
    path: &str,
    found: &FoundFile,
    stored: &'stored StoredFiles,
) -> Option<ScannedFile<'stored>> {
    let stored = stored.unchanged(path, found.fingerprint)?;
    Some(ScannedFile::Unchanged { stored, created_at: found.created_at })
}

fn read_file(
    source: &impl Source,
    path: String,
    found: FoundFile,
    started_at: Timestamp,
) -> Result<ScannedFile<'static>, Failure> {
    let read = || {
        let Metadata { tags, duration_ms } = source.read(&found.path)?;
        anyhow::Ok(ScannedFile::Read {
            path,
            created_at: found.created_at,
            fingerprint: found.fingerprint.trusted(started_at),
            tags,
            duration_ms,
        })
    };
    let read = panic::catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|panic| {
        let error = anyhow!("the reader panicked: {}", panic_message(&*panic));
        Err(error.context(format!("failed to read {}", found.path.display())))
    });
    read.map_err(|error| Failure { path: found.path, error: format!("{error:#}") })
}

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    let message = panic.downcast_ref::<&str>().copied();
    message.or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap_or("no message")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    use laravel::Application;
    use lofty::tag::ItemKey;

    use super::*;

    #[derive(Clone)]
    struct SlowSource {
        duration: fn(&Path) -> Duration,
        running: Arc<AtomicUsize>,
        most_running: Arc<AtomicUsize>,
    }

    impl SlowSource {
        fn new(duration: fn(&Path) -> Duration) -> Self {
            Self { duration, running: Arc::default(), most_running: Arc::default() }
        }
    }

    impl Source for SlowSource {
        fn find_audio_files(&self, _stop: &AtomicBool) -> (Vec<FoundFile>, Vec<Failure>) {
            unreachable!("only the reading phase is tested")
        }

        fn read(&self, path: &Path) -> anyhow::Result<Metadata> {
            let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_running.fetch_max(running, Ordering::SeqCst);
            thread::sleep((self.duration)(path));
            self.running.fetch_sub(1, Ordering::SeqCst);

            let name = path.to_str().unwrap();
            Ok(Metadata { tags: Tags::of(&[(ItemKey::TrackTitle, name)]), duration_ms: None })
        }
    }

    const FINGERPRINT: Fingerprint = Fingerprint { size: 1, modified_at: Timestamp::UNIX_EPOCH };

    fn found(path: &str) -> FoundFile {
        FoundFile {
            path: PathBuf::from(path),
            fingerprint: FINGERPRINT,
            created_at: Timestamp::UNIX_EPOCH,
        }
    }

    async fn read_all<'stored>(
        source: &SlowSource,
        paths: &[String],
        stored: &'stored StoredFiles,
    ) -> (Vec<ScannedFile<'stored>>, Vec<Failure>) {
        let found = paths.iter().map(|path| found(path)).collect();
        files(source, found, stored, ScanMode::Full, Timestamp::UNIX_EPOCH).await
    }

    /// GIVEN: more files than a scan reads at once, each taking a while.
    ///
    /// EXPECTED: as many reads as the limit run at once, and never more.
    #[laravel::test(app = crate::testing::create)]
    async fn reads_up_to_the_limit_at_once(_app: Application) {
        let source = SlowSource::new(|_| Duration::from_millis(20));
        let paths: Vec<String> =
            (0..scan::parallelism() * 3).map(|index| format!("{index}.flac")).collect();
        let stored = StoredFiles::new(Vec::new());

        let (scanned, failures) = read_all(&source, &paths, &stored).await;

        assert_eq!(scanned.len(), paths.len());
        assert!(failures.is_empty());
        assert_eq!(source.most_running.load(Ordering::SeqCst), scan::parallelism());
    }

    /// GIVEN: the same files read twice, once with reads finishing in path
    /// order and once in reverse.
    ///
    /// EXPECTED: both times the files come back sorted by path, the same.
    #[laravel::test(app = crate::testing::create)]
    async fn result_does_not_depend_on_read_order(_app: Application) {
        fn index(path: &Path) -> u64 {
            path.file_stem().unwrap().to_str().unwrap().parse().unwrap()
        }
        // Of the same length, so sorted as text they are in index order.
        let paths: Vec<String> = (10..26).map(|index| format!("{index}.flac")).collect();
        let in_order = SlowSource::new(|path| Duration::from_millis(index(path)));
        let in_reverse = SlowSource::new(|path| Duration::from_millis(40 - index(path)));
        let stored = StoredFiles::new(Vec::new());

        let (in_order, _) = read_all(&in_order, &paths, &stored).await;
        let (in_reverse, _) = read_all(&in_reverse, &paths, &stored).await;

        let files = |scanned: &[ScannedFile<'_>]| {
            scanned
                .iter()
                .map(|file| (file.path().to_owned(), file.tags().clone()))
                .collect::<Vec<_>>()
        };
        let in_order_paths: Vec<&str> = in_order.iter().map(ScannedFile::path).collect();
        assert_eq!(in_order_paths, paths.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(files(&in_reverse), files(&in_order));
    }
}
