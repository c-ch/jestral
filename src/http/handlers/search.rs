use laravel::pagination::SimplePaginator;
use laravel::prelude::*;
use serde::Serialize;

use crate::models::{Artist, Credit, Recording, Release};

const RECORDINGS_PER_PAGE: u64 = 10;
const RELEASES_PER_PAGE: u64 = 8;
const ARTISTS_PER_PAGE: u64 = 8;

#[laravel::query]
pub struct SearchQuery {
    #[default]
    q: String,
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

    let recordings = search_recordings(&q).await?;
    let releases = search_releases(&q).await?;
    let artists = search_artists(&q).await?;

    Ok(Json(SearchResults {
        q,
        recordings: Some(recordings),
        releases: Some(releases),
        artists: Some(artists),
    }))
}

async fn search_recordings(q: &str) -> laravel::Result<SimplePaginator<Recording>> {
    Recording::search(q)
        .with((
            Recording::credits.with(Credit::artists_in_order()),
            Recording::release.with(Release::credits.with(Credit::artists_in_order())),
        ))
        .order_by(Recording::title.asc())
        .simple_paginate(RECORDINGS_PER_PAGE)
        .page_name("recordings")
        .await
}

async fn search_releases(q: &str) -> laravel::Result<SimplePaginator<Release>> {
    Release::search(q)
        .with(Release::credits.with(Credit::artists_in_order()))
        .order_by(Release::title.asc())
        .simple_paginate(RELEASES_PER_PAGE)
        .page_name("releases")
        .await
}

async fn search_artists(q: &str) -> laravel::Result<SimplePaginator<Artist>> {
    Artist::search(q)
        .order_by(Artist::name.asc())
        .simple_paginate(ARTISTS_PER_PAGE)
        .page_name("artists")
        .await
}
