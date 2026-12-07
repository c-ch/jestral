use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::{SignedDuration, Timestamp};
use laravel::validation::invalid;

use crate::models::{Recording, User};

#[model]
pub struct Listen {
    pub id: i64,
    pub user_id: i64,
    pub recording_id: i64,
    pub started_at: Timestamp,
    pub played_seconds: i64,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub recording: BelongsTo<Recording>,
}

const MAX_THRESHOLD_MS: i64 = 240_000;
const CLOCK_SKEW: SignedDuration = SignedDuration::from_mins(5);

impl Listen {
    pub async fn record(
        user: &User,
        recording_uuid: Uuid,
        started_at: Timestamp,
        played_seconds: i64,
    ) -> laravel::Result<()> {
        let now = laravel::now().timestamp();
        if started_at > now + CLOCK_SKEW {
            invalid!(started_at => "The listen can't start in the future.");
        }
        if SignedDuration::from_secs(played_seconds) > now.duration_since(started_at) + CLOCK_SKEW {
            invalid!(played_seconds => "More was played than time has passed.");
        }

        let recording =
            Recording::query().filter(Recording::uuid.eq(recording_uuid)).first_or_fail().await?;
        if !Self::play_counts(played_seconds, recording.duration_ms) {
            return Ok(());
        }
        // Whole seconds, so a client resending the listen finds the one it recorded.
        let started_at = Timestamp::from_second(started_at.as_second())?;
        Self::first_or_create(
            Self::user_id.eq(user.id)
                & Self::recording_id.eq(recording.id)
                & Self::started_at.eq(started_at),
            create!(Listen { played_seconds, .. }),
        )
        .await?;
        Ok(())
    }

    /// Whether a play counts: from half the track, or from 4 minutes when that is sooner or the
    /// duration is unknown.
    fn play_counts(played_seconds: i64, duration_ms: Option<i64>) -> bool {
        let threshold_ms =
            duration_ms.map_or(MAX_THRESHOLD_MS, |duration| (duration / 2).min(MAX_THRESHOLD_MS));
        played_seconds * 1000 >= threshold_ms
    }
}

#[factory(Listen)]
pub struct ListenFactory;

impl ListenFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<Listen> {
        create!(Listen {
            user: User::factory(),
            recording: Recording::factory(),
            started_at: laravel::now(),
            played_seconds: 300,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GIVEN: plays of a short, a medium and a long track, and of one whose
    /// duration is unknown, just under and at their thresholds.
    ///
    /// EXPECTED: a play counts from half the track, or from 4 minutes when
    /// that is sooner or the duration is unknown, however short the track.
    #[test]
    fn a_play_counts_from_half_the_track_or_4_minutes() {
        let cases = [
            (Some(20_000), 9, false),
            (Some(20_000), 10, true),
            (Some(21_000), 10, false),
            (Some(180_000), 89, false),
            (Some(180_000), 90, true),
            (Some(600_000), 239, false),
            (Some(600_000), 240, true),
            (None, 239, false),
            (None, 240, true),
        ];
        for (duration_ms, played_seconds, expected) in cases {
            assert_eq!(
                Listen::play_counts(played_seconds, duration_ms),
                expected,
                "{played_seconds} s of {duration_ms:?} ms",
            );
        }
    }
}
