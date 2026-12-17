use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let connection = ConnectionConfig::new("sqlite://storage/app/database.sqlite?mode=rwc")
        // 64 MiB per connection keeps a scan's transaction, which touches every table, off the disk.
        .initialize("PRAGMA cache_size = -65536")
        .initialize("PRAGMA mmap_size = 268435456")
        .initialize("PRAGMA temp_store = MEMORY")
        .time_precision(0);

    let mut database = Database { default: "sqlite".to_owned(), ..Database::default() };
    database.add_connection("sqlite", connection).apply_env(env);

    database
}
