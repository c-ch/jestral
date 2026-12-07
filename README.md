# jestral

Self-hosted music server

## Setup

```sh
cargo run -- key:generate     # creates .env; then set MUSIC_DIR (an absolute path)
pnpm install
cargo run -- migrate
cargo run -- user:create admin --admin
cargo run -- library:scan --sync
```

## Development

```sh
pnpm dev                      # server, queue worker and Vite
cargo run -- migrate:fresh    # drop all tables and re-run migrations
cargo test                    # Rust tests
pnpm types:check && pnpm check
```

`laravel <command>` works too if the Laravel CLI is installed.
