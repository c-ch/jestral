pub mod cover;

use laravel::db::{self, Builder, Expr, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize, Serializer};

use crate::models::{Credit, Listen, Recording, Release, User};

#[derive(Clone, Copy, Default, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Date,
    #[default]
    AddedAt,
    PlayCount,
    PlayTime,
    LastPlayed,
}

#[derive(Clone, Copy, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Asc,
    Desc,
}

#[laravel::query]
#[derive(Serialize)]
pub struct Filters {
    sort: Option<Sort>,
    order: Option<Order>,
}

#[laravel::auth::page(home)]
pub async fn index(
    user: Authenticated<User>,
    Query(filters): Query<Filters>,
) -> laravel::Result<Page> {
    let sort = filters.sort.unwrap_or_default();
    let order = filters.order.unwrap_or(Order::Desc);
    let query = ordered(
        Release::query().with(Release::credits.with(Credit::artists_in_order())),
        &user,
        sort,
        order,
    );
    let releases =
        query.paginate(60).await?.on_each_side(1).appends(&filters).map(ReleaseWithCover);

    Ok(inertia::render("Releases/Index", props! { releases, sort, order }))
}

fn ordered(query: Builder<Release>, user: &User, sort: Sort, order: Order) -> Builder<Release> {
    // Ties keep the order they were created in, so pages split them without repeating one.
    let tie = match order {
        Order::Asc => Release::id.desc(),
        Order::Desc => Release::id.asc(),
    };
    let query = match sort {
        Sort::Date => {
            let date = db::raw!("coalesce(releases.original_date, releases.date)");
            query
                .order_by(db::raw!("coalesce(releases.original_date, releases.date) is null"))
                .order_by(match order {
                    Order::Asc => date.asc(),
                    Order::Desc => date.desc(),
                })
        }
        Sort::AddedAt => query.order_by(match order {
            Order::Asc => Release::added_at.asc(),
            Order::Desc => Release::added_at.desc(),
        }),
        Sort::PlayCount => {
            let metric = db::raw!("coalesce(stats.metric, 0)");
            join_listen_stats(query, user, col("*").count()).order_by(match order {
                Order::Asc => metric.asc(),
                Order::Desc => metric.desc(),
            })
        }
        Sort::PlayTime => {
            let metric = db::raw!("coalesce(stats.metric, 0)");
            join_listen_stats(query, user, col("listens.played_seconds").sum()).order_by(
                match order {
                    Order::Asc => metric.asc(),
                    Order::Desc => metric.desc(),
                },
            )
        }
        Sort::LastPlayed => {
            let metric = col("stats.metric");
            join_listen_stats(query, user, col("listens.started_at").max())
                .order_by(db::raw!("stats.metric is null"))
                .order_by(match order {
                    Order::Asc => metric.asc(),
                    Order::Desc => metric.desc(),
                })
        }
    };
    query.order_by(tie)
}

fn join_listen_stats(query: Builder<Release>, user: &User, metric: Expr) -> Builder<Release> {
    let stats = db::table("listens")
        .join("recordings", Recording::id.eq(Listen::recording_id))
        .filter(Listen::user_id.eq(user.id))
        .group_by([Recording::release_id])
        .select((Recording::release_id, metric.alias("metric")));
    query.left_join(db::sub(stats, "stats"), col("stats.release_id").eq(Release::id))
}

pub async fn show(mut release: Release) -> laravel::Result<Page> {
    release.load(Release::credits.with(Credit::artists_in_order())).await?;
    let recordings = release.tracklist().await?;
    let release = ReleaseWithCover(release);

    Ok(inertia::render("Releases/Show", props! { release, recordings }))
}

pub struct ReleaseWithCover(pub Release);

impl Serialize for ReleaseWithCover {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error;

        #[derive(Serialize)]
        struct Fields<'a> {
            #[serde(flatten)]
            release: &'a Release,
            cover_url: String,
        }

        let Self(release) = self;
        let cover_url = route!(cover::show, release = release, v = release.cover_version())
            .map_err(S::Error::custom)?;
        Fields { release, cover_url }.serialize(serializer)
    }
}
