use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::{fs, io};

use anyhow::Context;
use ignore::{WalkBuilder, WalkState};
use laravel::time::Timestamp;

use crate::audio;
use crate::scanner::scan::{self, Failure, FoundFile, Source};
use crate::scanner::stored_files::Fingerprint;
use crate::tag::{self, Metadata};

#[derive(Clone)]
pub struct FileSystem {
    root: PathBuf,
}

impl FileSystem {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn find(&self, path: PathBuf) -> Result<FoundFile, Failure> {
        let full_path = self.root.join(&path);
        let metadata = fs::metadata(&full_path)
            .with_context(|| format!("failed to read {}", full_path.display()))
            .and_then(|metadata| {
                let modified = metadata.modified().with_context(|| {
                    format!("failed to read the mtime of {}", full_path.display())
                })?;
                // Not every file system keeps birth times.
                let created = metadata.created().map_or(modified, |created| created.min(modified));
                let modified_at = Timestamp::try_from(modified)?;
                let created_at = Timestamp::try_from(created)?;
                Ok(FoundFile {
                    path: path.clone(),
                    fingerprint: Fingerprint { size: metadata.len(), modified_at },
                    created_at,
                })
            });
        metadata.map_err(|error| Failure { path, error: format!("{error:#}") })
    }

    fn relative(&self, path: &Path) -> PathBuf {
        path.trim_prefix(&self.root).to_owned()
    }
}

fn error_path(error: &ignore::Error) -> Option<&Path> {
    match error {
        ignore::Error::WithPath { path, .. } => Some(path),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
            error_path(err)
        }
        _ => None,
    }
}

impl Source for FileSystem {
    fn find_audio_files(&self, stop: &AtomicBool) -> (Vec<FoundFile>, Vec<Failure>) {
        // Gone, as when its drive isn't mounted, the music directory is taken
        // to be empty, so its files are marked missing until it is back.
        if fs::metadata(&self.root).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
            return (Vec::new(), Vec::new());
        }
        let (tx, rx) = mpsc::channel();
        // Listed by one thread per core, since listing a directory and
        // reading the metadata of its files mostly waits on the disk.
        WalkBuilder::new(&self.root)
            .standard_filters(false)
            .threads(scan::parallelism())
            .build_parallel()
            .run(|| {
                let tx = tx.clone();
                Box::new(move |entry| {
                    if stop.load(Ordering::Relaxed) {
                        return WalkState::Quit;
                    }
                    let found_file = match entry {
                        Ok(entry)
                            if entry.file_type().is_some_and(|file_type| file_type.is_dir()) =>
                        {
                            return WalkState::Continue;
                        }
                        Ok(entry) => {
                            let path = self.relative(entry.path());
                            if audio::Format::from_path(&path).is_none() {
                                return WalkState::Continue;
                            }
                            self.find(path)
                        }
                        Err(error) => {
                            // The walk puts a path on every error, but one
                            // without is put on the whole music directory, so
                            // no file is taken to be gone.
                            let path = error_path(&error)
                                .map_or_else(PathBuf::new, |path| self.relative(path));
                            Err(Failure { path, error: format!("failed to list {error}") })
                        }
                    };
                    let _ = tx.send(found_file);
                    WalkState::Continue
                })
            });
        drop(tx);

        let mut files = Vec::new();
        let mut failures = Vec::new();
        for found_file in rx {
            match found_file {
                Ok(file) => files.push(file),
                Err(failure) => failures.push(failure),
            }
        }
        (files, failures)
    }

    fn read(&self, path: &Path) -> anyhow::Result<Metadata> {
        let full_path = self.root.join(path);
        let mut file = fs::File::open(&full_path)
            .with_context(|| format!("failed to open {}", full_path.display()))?;
        tag::read(&mut file, &full_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, path: &str, contents: &[u8]) {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn found_paths(dir: &Path) -> Vec<PathBuf> {
        let (files, failures) =
            FileSystem::new(dir.to_owned()).find_audio_files(&AtomicBool::new(false));
        assert!(failures.is_empty(), "{failures:?}");
        let mut paths: Vec<PathBuf> = files.into_iter().map(|file| file.path).collect();
        paths.sort();
        paths
    }

    /// GIVEN: audio files at the top of the music directory, in a nested
    /// folder and in a hidden one.
    ///
    /// EXPECTED: the walk finds all of them, relative to the music directory.
    #[test]
    fn walk_finds_files_in_nested_and_hidden_folders() {
        let dir = tempfile::tempdir().unwrap();
        for path in ["1.flac", "a/b/2.mp3", ".hidden/3.ogg"] {
            write(dir.path(), path, b"audio");
        }

        assert_eq!(
            found_paths(dir.path()),
            [".hidden/3.ogg", "1.flac", "a/b/2.mp3"].map(PathBuf::from)
        );
    }

    /// GIVEN: an audio file next to a cover image and a text file.
    ///
    /// EXPECTED: the walk finds only the audio file.
    #[test]
    fn walk_skips_files_that_are_not_audio() {
        let dir = tempfile::tempdir().unwrap();
        for path in ["a/1.flac", "a/cover.jpg", "a/notes.txt"] {
            write(dir.path(), path, b"data");
        }

        assert_eq!(found_paths(dir.path()), [PathBuf::from("a/1.flac")]);
    }

    /// GIVEN: a symbolic link to an audio file.
    ///
    /// EXPECTED: the walk finds the link with the size of the file it links
    /// to, not of the link.
    #[cfg(unix)]
    #[test]
    fn symlinked_file_has_the_size_of_its_target() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "1.flac", &[0; 1000]);
        std::os::unix::fs::symlink(dir.path().join("1.flac"), dir.path().join("link.flac"))
            .unwrap();

        let (files, _) =
            FileSystem::new(dir.path().to_owned()).find_audio_files(&AtomicBool::new(false));

        let link = files.iter().find(|file| file.path == Path::new("link.flac")).unwrap();
        assert_eq!(link.fingerprint.size, 1000);
    }

    /// GIVEN: a folder that can't be listed, next to one that can.
    ///
    /// EXPECTED: the walk finds the files of the one that can, and fails on
    /// the other at its path.
    #[cfg(unix)]
    #[test]
    fn folder_that_cannot_be_listed_is_a_failure() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "open/1.flac", b"audio");
        write(dir.path(), "locked/2.flac", b"audio");
        let locked = dir.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let (files, failures) =
            FileSystem::new(dir.path().to_owned()).find_audio_files(&AtomicBool::new(false));
        // Listable again, so the directory can be deleted.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        let paths: Vec<&Path> = files.iter().map(|file| file.path.as_path()).collect();
        assert_eq!(paths, [Path::new("open/1.flac")]);
        let failed: Vec<&Path> = failures.iter().map(|failure| failure.path.as_path()).collect();
        assert_eq!(failed, [Path::new("locked")]);
    }

    /// GIVEN: a music directory that doesn't exist.
    ///
    /// EXPECTED: the walk finds nothing and doesn't fail, as for an empty one.
    #[test]
    fn missing_music_dir_is_empty() {
        let dir = tempfile::tempdir().unwrap();

        let (files, failures) =
            FileSystem::new(dir.path().join("missing")).find_audio_files(&AtomicBool::new(false));

        assert!(files.is_empty());
        assert!(failures.is_empty(), "{failures:?}");
    }

    /// GIVEN: a music directory that can't be listed.
    ///
    /// EXPECTED: the walk finds no files and fails once, on the music
    /// directory itself, so no file of an earlier scan is taken to be gone.
    #[cfg(unix)]
    #[test]
    fn unreadable_music_dir_is_one_failure_at_the_root() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let music_dir = dir.path().join("music");
        write(&music_dir, "1.flac", b"audio");
        fs::set_permissions(&music_dir, fs::Permissions::from_mode(0o000)).unwrap();

        let (files, failures) =
            FileSystem::new(music_dir.clone()).find_audio_files(&AtomicBool::new(false));
        fs::set_permissions(&music_dir, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(files.is_empty());
        let failed: Vec<&Path> = failures.iter().map(|failure| failure.path.as_path()).collect();
        assert_eq!(failed, [Path::new("")]);
    }

    /// GIVEN: a music directory with a file, walked after being told to stop.
    ///
    /// EXPECTED: the walk quits without finding the file.
    #[test]
    fn stopped_walk_finds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "file.flac", b"audio");

        let (found, failures) =
            FileSystem::new(dir.path().to_owned()).find_audio_files(&AtomicBool::new(true));

        assert!(found.is_empty());
        assert!(failures.is_empty(), "{failures:?}");
    }
}
