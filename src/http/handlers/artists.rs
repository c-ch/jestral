use laravel::inertia::{self, Page, props};

use crate::http::handlers::releases::ReleaseWithCover;
use crate::models::Artist;

pub async fn show(artist: Artist) -> laravel::Result<Page> {
    let discography = artist.discography().await?.map(ReleaseWithCover);

    Ok(inertia::render("Artists/Show", props! { artist, discography }))
}
