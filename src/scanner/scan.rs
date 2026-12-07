use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use laravel::task;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize, Serializer};

use crate::scanner::stored_files::Fingerprint;
use crate::scanner::{plan, read, save};
use crate::tag::Metadata;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Failure {
    #[serde(serialize_with = "serialize_lossy")]
    pub path: PathBuf,
    pub error: String,
}

fn serialize_lossy<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, laravel::prelude::Enum)]
#[serde(rename_all = "snake_case")]
pub enum ScanMode {
    Incremental,
    Full,
}

pub trait Source: Clone + Send + 'static {
    fn find_audio_files(&self, stop: &AtomicBool) -> (Vec<FoundFile>, Vec<Failure>);

    fn read(&self, path: &Path) -> anyhow::Result<Metadata>;
}

#[derive(Debug)]
pub struct ScanOutcome {
    pub files_found: usize,
    pub rows_written: usize,
    pub failures: Vec<Failure>,
}

pub struct FoundFile {
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
    pub created_at: Timestamp,
}

pub fn parallelism() -> usize {
    thread::available_parallelism().map_or(1, NonZero::get)
}

pub async fn scan(source: impl Source, mode: ScanMode) -> laravel::Result<ScanOutcome> {
    // Taken before the walk, since a file changed during the walk may keep
    // the mtime the walk saw.
    let started_at = laravel::now().timestamp();
    // Cancelling the scan drops this future, which can't stop the blocking
    // walk by itself.
    let stop = StopOnDrop(Arc::new(AtomicBool::new(false)));
    let (found, mut failures) = task::spawn_blocking({
        let source = source.clone();
        let stop = Arc::clone(&stop.0);
        move || source.find_audio_files(&stop)
    })
    .await?;
    let stored = save::load()
        .await
        .map_err(|error| error.context("failed to load the files of earlier scans"))?;

    let files_found = found.len();
    let (scanned, read_failures) = read::files(&source, found, &stored, mode, started_at).await;
    failures.extend(read_failures);
    failures.sort_by(|a, b| a.path.cmp(&b.path));

    let now = laravel::now().timestamp();
    let plan = plan::plan(&scanned, &stored, &failures, now);
    let rows_written =
        save::write(&plan, now).await.map_err(|error| error.context("failed to save the scan"))?;
    Ok(ScanOutcome { files_found, rows_written, failures })
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use laravel::Application;

    use super::*;
    use crate::models::Recording;
    use crate::scanner::FileSystem;

    #[derive(Clone)]
    struct PanickingSource;

    impl Source for PanickingSource {
        fn find_audio_files(&self, _stop: &AtomicBool) -> (Vec<FoundFile>, Vec<Failure>) {
            let file = FoundFile {
                path: PathBuf::from("panics.flac"),
                fingerprint: Fingerprint { size: 0, modified_at: Timestamp::UNIX_EPOCH },
                created_at: Timestamp::UNIX_EPOCH,
            };
            (vec![file], Vec::new())
        }

        fn read(&self, _path: &Path) -> anyhow::Result<Metadata> {
            panic!("the reader panicked on purpose")
        }
    }

    /// GIVEN: a file that makes the reader panic.
    ///
    /// EXPECTED: the scan finishes, listing the file as a failure.
    #[laravel::test(app = crate::testing::create)]
    async fn reader_panic_is_a_failure(_app: Application) {
        let failures = scan(PanickingSource, ScanMode::Incremental).await.unwrap().failures;

        let paths: Vec<&Path> = failures.iter().map(|failure| failure.path.as_path()).collect();
        assert_eq!(paths, [Path::new("panics.flac")]);
    }

    /// GIVEN: a failure for a path that isn't UTF-8.
    ///
    /// EXPECTED: it serializes, with the invalid bytes replaced.
    #[cfg(unix)]
    #[test]
    fn failure_with_non_utf8_path_serializes() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let failure = Failure {
            path: PathBuf::from(OsStr::from_bytes(b"broken\xff.flac")),
            error: "not UTF-8".to_owned(),
        };

        let json = serde_json::to_value(&failure).unwrap();

        assert_eq!(
            json,
            serde_json::json!({ "path": "broken\u{fffd}.flac", "error": "not UTF-8" })
        );
    }

    /// GIVEN: a file whose name isn't UTF-8, holding no audio.
    ///
    /// EXPECTED: the scan fails on it for its name, without reading it, and
    /// saves nothing.
    #[cfg(unix)]
    #[laravel::test(app = crate::testing::create)]
    async fn file_whose_name_is_not_utf8_is_a_failure(_app: Application) {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let music_dir = dir.path().join("music");
        fs::create_dir(&music_dir).unwrap();
        let name = OsStr::from_bytes(b"bad\xff.flac");
        fs::write(music_dir.join(name), b"not audio").unwrap();

        let failures =
            scan(FileSystem::new(music_dir), ScanMode::Incremental).await.unwrap().failures;

        let [failure] = failures.as_slice() else { panic!("expected one failure: {failures:?}") };
        assert_eq!(failure.path, Path::new(name));
        assert_eq!(failure.error, format!("{} is not valid UTF-8", Path::new(name).display()));
        assert_eq!(Recording::query().count().await.unwrap(), 0);
    }

    #[derive(Clone)]
    struct EndlessWalk {
        stopped: Arc<AtomicBool>,
    }

    impl Source for EndlessWalk {
        fn find_audio_files(&self, stop: &AtomicBool) -> (Vec<FoundFile>, Vec<Failure>) {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.stopped.store(true, Ordering::Relaxed);
            (Vec::new(), Vec::new())
        }

        fn read(&self, _path: &Path) -> anyhow::Result<Metadata> {
            unreachable!("the walk finds no files")
        }
    }

    /// GIVEN: a scan whose walk runs until it is told to stop.
    ///
    /// EXPECTED: cancelling the scan stops the walk.
    #[laravel::test(app = crate::testing::create)]
    async fn cancelling_scan_stops_walk(_app: Application) {
        let source = EndlessWalk { stopped: Arc::default() };
        let task = task::spawn({
            let source = source.clone();
            async move { scan(source, ScanMode::Incremental).await }
        });
        task::sleep(Duration::from_millis(50)).await;

        task.abort();

        for _ in 0..1000 {
            if source.stopped.load(Ordering::Relaxed) {
                return;
            }
            task::sleep(Duration::from_millis(10)).await;
        }
        panic!("the walk didn't stop");
    }
}
