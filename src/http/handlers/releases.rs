pub mod cover;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::models::{Release, ReleaseSort, SortOrder, User};

#[laravel::query]
#[derive(Serialize)]
pub struct Filters {
    sort: Option<ReleaseSort>,
    order: Option<SortOrder>,
}

#[laravel::auth::page(home)]
pub async fn index(
    user: Authenticated<User>,
    Query(filters): Query<Filters>,
) -> laravel::Result<Page> {
    let sort = filters.sort.unwrap_or_default();
    let order = filters.order.unwrap_or_default();
    let releases =
        Release::ordered(&user, sort, order).paginate(60).await?.on_each_side(1).appends(&filters);

    Ok(inertia::render("Releases/Index", props! { releases, sort, order }))
}

pub async fn show(mut release: Release) -> laravel::Result<Page> {
    release.load_credits().await?;
    let recordings = release.tracklist().await?;

    Ok(inertia::render("Releases/Show", props! { release, recordings }))
}
