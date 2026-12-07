use laravel::console::{Console, command};

use crate::jobs::ScanLibrary;
use crate::scanner::ScanMode;

/// Scan the music directory into the library.
#[command("library:scan")]
async fn library_scan(
    /// Read every file again, even those that look unchanged.
    #[arg(long)]
    full: bool,
    /// Scan in this process instead of queueing the scan.
    #[arg(long)]
    sync: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mode = if full { ScanMode::Full } else { ScanMode::Incremental };
    let started =
        if sync { ScanLibrary::run(mode).await? } else { ScanLibrary::queue(mode).await? };
    if started.is_none() {
        console.error("A scan is already running.");
        return Ok(1);
    }
    console.success(if sync { "The library is scanned." } else { "The scan is queued." });
    Ok(0)
}
