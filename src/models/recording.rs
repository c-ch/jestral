use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, IntoEager, create, factory, model};
use laravel::prelude::*;
use laravel::search::Searchable;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Credit, Release};

#[model(route_key = "uuid", searchable)]
pub struct Recording {
    #[serde(skip)]
    pub id: i64,
    #[serde(rename = "id")]
    pub uuid: Uuid,
    #[serde(skip)]
    pub path: String,
    #[serde(skip)]
    pub size: Option<i64>,
    #[serde(skip)]
    pub modified_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub missing_since: Option<Timestamp>,
    pub added_at: Timestamp,
    #[serde(skip)]
    pub release_id: i64,
    pub medium_position: i64,
    pub position: Option<i64>,
    #[search(text, sortable)]
    pub title: Option<String>,
    pub musicbrainz_track_id: Option<String>,
    pub musicbrainz_recording_id: Option<String>,

    #[belongs_to]
    pub release: BelongsTo<Release>,
    #[has_many]
    pub credits: HasMany<Credit>,
}

impl Searchable for Recording {}

impl Recording {
    pub fn ordered_credits() -> impl IntoEager<Recording> {
        Recording::credits.with(Credit::artists_in_order())
    }
}

#[factory(Recording)]
pub struct RecordingFactory;

impl RecordingFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Recording> {
        create!(Recording {
            uuid: fake.uuid(),
            path: format!("{}.flac", fake.uuid()),
            added_at: laravel::now(),
            release: Release::factory(),
            medium_position: 1,
            title: fake.words(3),
        })
    }
}
