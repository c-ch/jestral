use std::cmp::Reverse;

use laravel::db::{self, col};
use laravel::model::{BelongsToMany, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::models::{Credit, CreditArtist, Recording, Release, ReleaseType, Role};
use crate::uuid;

#[model(route_key = "uuid")]
pub struct Artist {
    #[serde(skip)]
    pub id: i64,
    #[serde(rename = "id")]
    pub uuid: Uuid,
    pub name: String,
    pub musicbrainz_id: Option<String>,

    #[belongs_to_many]
    pub credits: BelongsToMany<Credit, CreditArtist>,
}

#[derive(Serialize)]
pub struct Discography<T = Release> {
    pub albums: Vec<T>,
    pub eps: Vec<T>,
    pub singles: Vec<T>,
    pub other: Vec<T>,
    pub appears_on: Vec<T>,
}

impl<T> Discography<T> {
    pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> Discography<U> {
        let mut map = |releases: Vec<T>| releases.into_iter().map(&mut f).collect();
        Discography {
            albums: map(self.albums),
            eps: map(self.eps),
            singles: map(self.singles),
            other: map(self.other),
            appears_on: map(self.appears_on),
        }
    }
}

impl Artist {
    pub fn uuid_for(name: &str) -> Uuid {
        // ASCII-only folding matches SQLite's UNIQUE COLLATE NOCASE on artists.name.
        uuid::v8(uuid::ARTIST, name.to_ascii_lowercase().as_bytes())
    }

    /// Each part newest first, undated last.
    pub async fn discography(&self) -> laravel::Result<Discography> {
        let credited = |role: Role| {
            db::table("credit_artists")
                .join("credits", col("credits.id").eq(col("credit_artists.credit_id")))
                .filter(col("credit_artists.artist_id").eq(self.id) & Credit::role.eq(role))
        };
        let album_artist_releases = credited(Role::AlbumArtist)
            .filter(Credit::release_id.is_not_null())
            .select([Credit::release_id]);
        let recording_artist_releases = credited(Role::Artist)
            .join("recordings", col("recordings.id").eq(col("credits.recording_id")))
            .select([Recording::release_id]);

        let mut releases = Release::query()
            .filter(
                Release::id.is_in(db::union([album_artist_releases, recording_artist_releases])),
            )
            .with(Release::credits.with(Credit::artists_in_order()))
            .order_by(Release::id.asc())
            .get()
            .await?;
        releases.sort_by(|a, b| {
            (Reverse(sort_date(a)), &a.title).cmp(&(Reverse(sort_date(b)), &b.title))
        });

        let mut discography = Discography {
            albums: Vec::new(),
            eps: Vec::new(),
            singles: Vec::new(),
            other: Vec::new(),
            appears_on: Vec::new(),
        };
        for release in releases {
            let is_album_artist = release.credits.iter().any(|credit| {
                credit.role == Role::AlbumArtist
                    && credit.artists.iter().any(|artist| artist.id == self.id)
            });
            let part = match release.release_type {
                _ if !is_album_artist => &mut discography.appears_on,
                Some(ReleaseType::Album) => &mut discography.albums,
                Some(ReleaseType::Ep) => &mut discography.eps,
                Some(ReleaseType::Single) => &mut discography.singles,
                Some(ReleaseType::Broadcast | ReleaseType::Other) | None => &mut discography.other,
            };
            part.push(release);
        }
        Ok(discography)
    }
}

fn sort_date(release: &Release) -> Option<&str> {
    release.original_date.as_deref().or(release.date.as_deref())
}
