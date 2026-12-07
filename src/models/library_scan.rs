use laravel::db::Json;
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::scanner::{Failure, ScanMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ScanStatus {
    Scanning,
    Finished,
    Failed,
}

#[model]
pub struct LibraryScan {
    pub id: i64,
    pub mode: ScanMode,
    pub status: ScanStatus,
    #[default]
    pub files_found: i64,
    pub failures: Option<Json<Vec<Failure>>>,
    pub error: Option<String>,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
}

impl LibraryScan {
    pub async fn latest() -> laravel::Result<Option<Self>> {
        Self::query().order_by(Self::id.desc()).first().await
    }
}
