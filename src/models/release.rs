use laravel::db::{self, Builder, Expr, Json, col};
use laravel::model::{Faker, HasMany, IntoCreate, IntoEager, create, factory, model};
use laravel::prelude::*;
use laravel::search::Searchable;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use strum::EnumString;

use crate::models::{Credit, Listen, Recording, User};

#[model(route_key = "uuid", searchable)]
pub struct Release {
    #[serde(skip)]
    pub id: i64,
    #[serde(rename = "id")]
    pub uuid: Uuid,
    #[search(text, sortable)]
    pub title: Option<String>,
    #[column("type")]
    #[serde(rename = "type")]
    pub release_type: Option<ReleaseType>,
    pub original_date: Option<String>,
    pub date: Option<String>,
    pub country: Option<String>,
    pub barcode: Option<String>,
    pub labels: Json<Vec<ReleaseLabel>>,
    pub mediums: Json<Vec<Medium>>,
    pub genres: Json<Vec<String>>,
    pub musicbrainz_id: Option<String>,
    pub musicbrainz_release_group_id: Option<String>,
    pub added_at: Timestamp,
    /// Microsecond timestamp of the last save, or `None` once found to have no cover.
    #[default]
    pub cover_version: Option<i64>,
    #[serde(skip)]
    pub cover_hash: Option<String>,

    #[has_many]
    pub recordings: HasMany<Recording>,
    #[has_many]
    pub credits: HasMany<Credit>,
}

impl Searchable for Release {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseLabel {
    pub label: Option<String>,
    pub catalog_number: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Medium {
    pub position: i64,
    pub format: Option<String>,
    pub title: Option<String>,
}

/// The MusicBrainz primary type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum, EnumString)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum ReleaseType {
    Album,
    Ep,
    Single,
    Broadcast,
    Other,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseSort {
    Date,
    #[default]
    AddedAt,
    PlayCount,
    PlayTime,
    LastPlayed,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    Asc,
    #[default]
    Desc,
}

impl Release {
    pub fn ordered_credits() -> impl IntoEager<Release> {
        Release::credits.with(Credit::artists_in_order())
    }

    pub fn ordered(user: &User, sort: ReleaseSort, order: SortOrder) -> Builder<Release> {
        // Ties keep the order they were created in, so pages split them without repeating one.
        let tie = match order {
            SortOrder::Asc => Release::id.desc(),
            SortOrder::Desc => Release::id.asc(),
        };
        let query = Release::query().with(Self::ordered_credits());
        let query = match sort {
            ReleaseSort::Date => {
                let date = db::raw!("coalesce(releases.original_date, releases.date)");
                query
                    .order_by(db::raw!("coalesce(releases.original_date, releases.date) is null"))
                    .order_by(match order {
                        SortOrder::Asc => date.asc(),
                        SortOrder::Desc => date.desc(),
                    })
            }
            ReleaseSort::AddedAt => query.order_by(match order {
                SortOrder::Asc => Release::added_at.asc(),
                SortOrder::Desc => Release::added_at.desc(),
            }),
            ReleaseSort::PlayCount => {
                let metric = db::raw!("coalesce(stats.metric, 0)");
                join_listen_stats(query, user, col("*").count()).order_by(match order {
                    SortOrder::Asc => metric.asc(),
                    SortOrder::Desc => metric.desc(),
                })
            }
            ReleaseSort::PlayTime => {
                let metric = db::raw!("coalesce(stats.metric, 0)");
                join_listen_stats(query, user, col("listens.played_seconds").sum()).order_by(
                    match order {
                        SortOrder::Asc => metric.asc(),
                        SortOrder::Desc => metric.desc(),
                    },
                )
            }
            ReleaseSort::LastPlayed => {
                let metric = col("stats.metric");
                join_listen_stats(query, user, col("listens.started_at").max())
                    .order_by(db::raw!("stats.metric is null"))
                    .order_by(match order {
                        SortOrder::Asc => metric.asc(),
                        SortOrder::Desc => metric.desc(),
                    })
            }
        };
        query.order_by(tie)
    }

    pub async fn load_credits(&mut self) -> laravel::Result<()> {
        self.load(Self::ordered_credits()).await
    }

    pub fn effective_date(&self) -> Option<&str> {
        self.original_date.as_deref().or(self.date.as_deref())
    }

    /// Its recordings with their credits, in the order of the tracklist.
    pub async fn tracklist(&self) -> laravel::Result<Vec<Recording>> {
        let mut recordings = Recording::query()
            .filter(Recording::release_id.eq(self.id))
            .with(Recording::ordered_credits())
            .get()
            .await?;
        recordings.sort_by(|a, b| a.order().cmp(&b.order()));
        Ok(recordings)
    }

    /// Paths of its present recordings, in the order of the tracklist.
    pub async fn present_recording_paths(&self) -> laravel::Result<Vec<String>> {
        let mut recordings = Recording::query()
            .filter(Recording::release_id.eq(self.id))
            .filter(Recording::missing_since.is_null())
            .get()
            .await?;
        recordings.sort_by(|a, b| a.order().cmp(&b.order()));
        Ok(recordings.into_iter().map(|recording| recording.path).collect())
    }
}

fn join_listen_stats(query: Builder<Release>, user: &User, metric: Expr) -> Builder<Release> {
    let stats = db::table("listens")
        .join("recordings", Recording::id.eq(Listen::recording_id))
        .filter(Listen::user_id.eq(user.id))
        .group_by([Recording::release_id])
        .select((Recording::release_id, metric.alias("metric")));
    query.left_join(db::sub(stats, "stats"), col("stats.release_id").eq(Release::id))
}

impl Recording {
    fn order(&self) -> (i64, i64, &str) {
        release_order(self.medium_position, self.position, &self.path)
    }
}

pub fn release_order(medium: i64, position: Option<i64>, path: &str) -> (i64, i64, &str) {
    (medium, position.unwrap_or(i64::MAX), path)
}

#[factory(Release)]
pub struct ReleaseFactory;

impl ReleaseFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Release> {
        create!(Release {
            uuid: fake.uuid(),
            title: fake.words(2),
            labels: Json(Vec::<ReleaseLabel>::new()),
            mediums: Json(vec![Medium { position: 1, format: None, title: None }]),
            genres: Json(Vec::<String>::new()),
            added_at: laravel::now(),
        })
    }
}
