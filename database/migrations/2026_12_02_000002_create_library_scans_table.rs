use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("library_scans", |table| {
            table.id();
            table.string("mode");
            table.string("status");
            table.integer("files_found").default(0);
            table.json("failures").nullable();
            table.text("error").nullable();
            table.timestamp("started_at");
            table.timestamp("finished_at").nullable();
        })
        .await
}
