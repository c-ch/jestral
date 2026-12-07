use laravel::cache::{self, Lock};
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::queue::{Queueable, job};

use crate::config::music::Music;
use crate::models::{LibraryScan, ScanStatus};
use crate::scanner::{self, FileSystem, ScanMode};

const LOCK: &str = "library-scan";

#[derive(Queueable)]
pub struct ScanLibrary {
    scan: LibraryScan,
    lock_owner: String,
}

#[job(queue = "library", timeout = 6.hours())]
impl ScanLibrary {
    async fn handle(self) -> laravel::Result<()> {
        let mut scan = self.scan;
        let music_dir = laravel::config().section::<Music>().dir.0.clone();
        let outcome = scanner::scan(FileSystem::new(music_dir), scan.mode).await?;

        let files_found = i64::try_from(outcome.files_found)?;
        update!(scan {
            status: ScanStatus::Finished,
            files_found,
            failures: Some(Json(outcome.failures)),
            finished_at: laravel::now(),
        })
        .await?;
        cache::restore_lock(LOCK, &self.lock_owner)?.release().await?;
        Ok(())
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut scan = self.scan;
        let updated = update!(scan {
            status: ScanStatus::Failed,
            error: Some(format!("{error:#}")),
            finished_at: laravel::now(),
        })
        .await;
        let released = cache::restore_lock(LOCK, &self.lock_owner)?.release().await;
        updated?;
        released?;
        Ok(())
    }
}

impl ScanLibrary {
    /// Queue a scan, or return `None` while another scan is queued or running.
    pub async fn queue(mode: ScanMode) -> laravel::Result<Option<LibraryScan>> {
        let Some((job, lock)) = Self::begin(mode).await? else {
            return Ok(None);
        };
        let scan = job.scan.clone();
        if let Err(error) = job.dispatch().await {
            let still_scanning = LibraryScan::find(scan.id)
                .await
                .ok()
                .flatten()
                .is_some_and(|row| row.status == ScanStatus::Scanning);
            if still_scanning {
                let _ = scan.delete().await;
            }
            let _ = lock.release().await;
            return Err(error);
        }
        Ok(Some(scan))
    }

    /// Run a scan in this process, or return `None` while another scan is queued or running.
    pub async fn run(mode: ScanMode) -> laravel::Result<Option<LibraryScan>> {
        let Some((job, _lock)) = Self::begin(mode).await? else {
            return Ok(None);
        };
        let id = job.scan.id;
        // `dispatch_sync` runs `handle` and `failed`, which release the lock.
        job.dispatch_sync().await?;
        let scan = LibraryScan::find_or_fail(id).await?;
        Ok(Some(scan))
    }

    async fn begin(mode: ScanMode) -> laravel::Result<Option<(Self, Lock)>> {
        // Longer than the job's timeout, so the job releases it.
        let lock = cache::lock(LOCK, 7.hours())?;
        if !lock.acquire().await? {
            return Ok(None);
        }
        let scan = match create!(LibraryScan {
            mode,
            status: ScanStatus::Scanning,
            started_at: laravel::now(),
        })
        .await
        {
            Ok(scan) => scan,
            Err(error) => {
                let _ = lock.release().await;
                return Err(error);
            }
        };
        let lock_owner = lock.owner().to_owned();
        Ok(Some((Self { scan, lock_owner }, lock)))
    }
}
