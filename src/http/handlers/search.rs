use laravel::pagination::SimplePaginator;
use laravel::prelude::*;
use laravel::task;
use serde::{Deserialize, Serialize};

use crate::models::{Artist, Credit, Recording, Release};

#[derive(Clone, Copy, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SearchSection {
    Recordings,
    Releases,
    Artists,
}

#[laravel::query]
pub struct SearchQuery {
    #[default]
    q: String,
    section: Option<SearchSection>,
}

#[derive(Serialize)]
pub struct SearchResults {
    q: String,
    recordings: Option<SimplePaginator<Recording>>,
    releases: Option<SimplePaginator<Release>>,
    artists: Option<SimplePaginator<Artist>>,
}

pub async fn index(Query(query): Query<SearchQuery>) -> laravel::Result<Json<SearchResults>> {
    let q = query.q.trim().to_owned();
    if q.is_empty() {
        return Ok(Json(SearchResults { q, recordings: None, releases: None, artists: None }));
    }

    let (recordings, releases, artists) = match query.section {
        None => {
            let (recordings, releases, artists) =
                task::try_join!(search_recordings(&q), search_releases(&q), search_artists(&q))?;
            (Some(recordings), Some(releases), Some(artists))
        }
        Some(SearchSection::Recordings) => (Some(search_recordings(&q).await?), None, None),
        Some(SearchSection::Releases) => (None, Some(search_releases(&q).await?), None),
        Some(SearchSection::Artists) => (None, None, Some(search_artists(&q).await?)),
    };

    Ok(Json(SearchResults { q, recordings, releases, artists }))
}

async fn search_recordings(q: &str) -> laravel::Result<SimplePaginator<Recording>> {
    const PER_PAGE: u64 = 10;

    Recording::search(q)
        .with((
            Recording::credits.with(Credit::artists_in_order()),
            Recording::release.with(Release::credits.with(Credit::artists_in_order())),
        ))
        .order_by(Recording::title.asc())
        .simple_paginate(PER_PAGE)
        .page_name("recordings")
        .await
}

async fn search_releases(q: &str) -> laravel::Result<SimplePaginator<Release>> {
    const PER_PAGE: u64 = 8;

    Release::search(q)
        .with(Release::credits.with(Credit::artists_in_order()))
        .order_by(Release::title.asc())
        .simple_paginate(PER_PAGE)
        .page_name("releases")
        .await
}

async fn search_artists(q: &str) -> laravel::Result<SimplePaginator<Artist>> {
    const PER_PAGE: u64 = 8;

    Artist::search(q)
        .order_by(Artist::name.asc())
        .simple_paginate(PER_PAGE)
        .page_name("artists")
        .await
}
