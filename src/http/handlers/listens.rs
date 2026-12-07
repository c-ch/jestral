use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Listen, User};

#[laravel::input]
#[validate(authenticated)]
pub struct StoreListen {
    #[validate(required)]
    recording_id: Uuid,
    #[validate(required)]
    started_at: Timestamp,
    #[validate(required, min_value(0))]
    played_seconds: i64,
}

pub async fn store(
    user: Authenticated<User>,
    Valid(listen): Valid<StoreListen>,
) -> laravel::Result<StatusCode> {
    Listen::record(&user, listen.recording_id, listen.started_at, listen.played_seconds).await?;

    Ok(StatusCode::NO_CONTENT)
}
