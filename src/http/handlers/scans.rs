use laravel::prelude::*;

use crate::jobs::ScanLibrary;
use crate::models::AdminPolicy;
use crate::scanner::ScanMode;

#[laravel::input]
#[validate(authorize(AdminPolicy::manage))]
pub struct StoreScan {
    #[serde(default)]
    full: bool,
}

pub async fn store(Valid(input): Valid<StoreScan>) -> laravel::Result<Redirect> {
    let mode = if input.full { ScanMode::Full } else { ScanMode::Incremental };
    ScanLibrary::queue(mode)
        .await?
        .ok_or_else(|| laravel::abort_with(409, "A scan is already running."))?;

    Ok(Redirect::back())
}
