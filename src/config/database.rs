use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut connection = ConnectionConfig::new("sqlite://storage/app/database.sqlite?mode=rwc")
        // WAL lets requests keep reading while a scan holds its write transaction.
        .initialize("PRAGMA journal_mode = WAL")
        // With WAL, NORMAL can't corrupt the database on a crash, only lose the latest commits.
        .initialize("PRAGMA synchronous = NORMAL")
        // 64 MiB per connection keeps a scan's transaction, which touches every table, off the disk.
        .initialize("PRAGMA cache_size = -65536")
        .initialize("PRAGMA temp_store = MEMORY");
    connection.time_precision = 0;

    let mut database = Database { default: "sqlite".to_owned(), ..Database::default() };
    database.add_connection("sqlite", connection).apply_env(env);

    database
}
