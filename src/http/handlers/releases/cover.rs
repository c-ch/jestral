use laravel::container::Inject;
use laravel::storage::FileResponse;

use crate::models::Release;
use crate::services::CoverCache;

pub async fn show(release: Release, covers: Inject<CoverCache>) -> laravel::Result<FileResponse> {
    covers.response(&release).await?.ok_or_else(|| laravel::abort(404))
}
