mod library_scan;
mod user_create;

use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("library:scan").daily();
}
