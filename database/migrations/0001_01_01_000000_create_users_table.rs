use laravel::db::{AnyTransaction, col};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.uuid("uuid").unique();
            // NOCASE folds ASCII only, so names differing in non-ASCII case are distinct users.
            table.string("username").unique().collation("NOCASE");
            table.boolean("is_admin").default(false);
            table.string("password");
            table.remember_token();
            table.timestamps();
            table.check("users_username_check", col("username").ne(""));
        })
        .await
}
