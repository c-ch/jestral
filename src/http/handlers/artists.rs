use laravel::inertia::{self, Page, props};

use crate::models::Artist;

pub async fn show(artist: Artist) -> laravel::Result<Page> {
    let discography = artist.discography().await?;

    Ok(inertia::render("Artists/Show", props! { artist, discography }))
}
