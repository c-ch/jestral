use laravel::db::{AnyTransaction, col};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("listens", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            // Listens can't be scanned back, so a recording with listens can't be deleted.
            table.foreign_id("recording_id").constrained().restrict_on_delete();
            table.timestamp("started_at").index();
            table.index(["recording_id", "started_at"]);
            table.integer("played_seconds");
            table.unique(["user_id", "recording_id", "started_at"]);
            table.index(["user_id", "started_at"]);
            table.check("listens_played_seconds_check", col("played_seconds").ge(0));
        })
        .await
}
