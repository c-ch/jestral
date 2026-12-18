use laravel::model::{BelongsToMany, IntoEager, join_row, model};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use strum::EnumIter;

use crate::models::Artist;

#[model]
pub struct Credit {
    pub id: i64,
    #[serde(skip)]
    pub release_id: Option<i64>,
    #[serde(skip)]
    pub recording_id: Option<i64>,
    pub role: Role,
    pub name: String,
    pub sort_name: Option<String>,

    #[belongs_to_many]
    pub artists: BelongsToMany<Artist, CreditArtist>,
}

impl Credit {
    pub(super) fn artists_in_order() -> impl IntoEager<Credit> {
        Credit::artists.query(|artists| artists.order_by(CreditArtist::position.asc()))
    }
}

#[join_row(table = "credit_artists")]
pub struct CreditArtist {
    pub position: i64,
    pub join_phrase: Option<String>,
}

/// What a credit is for, named after the tag it comes from.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Enum, EnumIter,
)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    AlbumArtist,
    Artist,
    Composer,
    Lyricist,
    Producer,
    Remixer,
    Conductor,
    Arranger,
}

impl Role {
    pub fn of_recordings() -> impl Iterator<Item = Self> {
        use strum::IntoEnumIterator;

        Self::iter().filter(|role| *role != Self::AlbumArtist)
    }
}
