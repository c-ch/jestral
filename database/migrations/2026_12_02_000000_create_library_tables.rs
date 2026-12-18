use laravel::db::{self, Transaction, col};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("artists", |table| {
            table.id();
            table.uuid("uuid").unique();
            table.string("name").unique().collation("NOCASE");
            table.text("musicbrainz_id").nullable();
            table.check("artists_name_check", db::raw!("name <> '' AND name = trim(name)"));
        })
        .await?;

    tx.schema()
        .create("releases", |table| {
            table.id();
            table.uuid("uuid").unique();
            // NULL when the files have no usable album tag; naming it is up to the UI.
            table.text("title").nullable();
            table.text("type").nullable();
            table.text("original_date").nullable();
            table.text("date").nullable();
            table.text("country").nullable();
            table.text("barcode").nullable();
            table.json("labels");
            table.json("mediums");
            table.json("genres");
            table.text("musicbrainz_id").nullable();
            table.text("musicbrainz_release_group_id").nullable();
            table.timestamp("added_at").index();
            table.big_integer("cover_version").nullable().default(0);
            table.text("cover_hash").nullable();
            table.check("releases_title_check", col("title").ne(""));
            table.check(
                "releases_type_check",
                db::raw!("type IN ('album', 'ep', 'single', 'broadcast', 'other')"),
            );
            table.check("releases_labels_check", db::raw!("json_type(labels) = 'array'"));
            table.check("releases_mediums_check", db::raw!("json_type(mediums) = 'array'"));
            table.check("releases_genres_check", db::raw!("json_type(genres) = 'array'"));
        })
        .await?;
    // Matches the search query's `ORDER BY title ASC, id DESC` so SQLite scans the index without sorting.
    db::query!(tx, "CREATE INDEX releases_title_id_index ON releases (title ASC, id DESC)")
        .statement()
        .await?;

    tx.schema()
        .create("recordings", |table| {
            table.id();
            table.uuid("uuid").unique();
            // Relative to the music directory, so the library survives it being mounted elsewhere.
            table.text("path");
            table.big_integer("size").nullable();
            // Text with nanoseconds, since a fingerprint compares the exact mtime.
            table.text("modified_at").nullable();
            table.big_integer("duration_ms").nullable();
            table.timestamp("missing_since").nullable();
            table.timestamp("added_at");
            table.foreign_id("release_id").constrained().restrict_on_delete();
            table.integer("medium_position");
            table.integer("position").nullable();
            table.text("title").nullable();
            table.text("musicbrainz_track_id").nullable();
            table.text("musicbrainz_recording_id").nullable();
            table.index(["release_id", "medium_position"]);
            table.check("recordings_path_check", db::raw!("path <> '' AND path NOT LIKE '/%'"));
            table.check("recordings_size_check", col("size").ge(0));
            table.check("recordings_duration_ms_check", col("duration_ms").gt(0));
            table.check(
                "recordings_fingerprint_check",
                db::raw!("(size IS NULL) = (modified_at IS NULL)"),
            );
        })
        .await?;
    // A new file can take the path of a missing one.
    db::query!(
        tx,
        "CREATE UNIQUE INDEX recordings_path_unique ON recordings (path) WHERE missing_since IS NULL"
    )
    .statement()
    .await?;
    // Matches the search query's `ORDER BY title ASC, id DESC` so SQLite scans the index without sorting.
    db::query!(tx, "CREATE INDEX recordings_title_id_index ON recordings (title ASC, id DESC)")
        .statement()
        .await?;

    tx.schema()
        .create("recording_tags", |table| {
            table.foreign_id("recording_id").primary().constrained().cascade_on_delete();
            table.json("tags").default("{}");
            table.check("recording_tags_tags_check", db::raw!("json_type(tags) = 'object'"));
        })
        .await?;

    tx.schema()
        .create("credits", |table| {
            table.id();
            table.foreign_id("release_id").nullable().constrained().cascade_on_delete();
            table.foreign_id("recording_id").nullable().constrained().cascade_on_delete();
            table.text("role");
            table.text("name");
            table.text("sort_name").nullable();
            table.unique(["release_id", "role"]);
            table.unique(["recording_id", "role"]);
            table.check("credits_name_check", db::raw!("name <> ''"));
            table.check(
                "credits_role_check",
                db::raw!(
                    "(release_id IS NOT NULL AND recording_id IS NULL AND role = 'albumartist') \
                     OR (recording_id IS NOT NULL AND release_id IS NULL AND role IN ('artist', \
                     'composer', 'lyricist', 'producer', 'remixer', 'conductor', 'arranger'))"
                ),
            );
        })
        .await?;

    tx.schema()
        .create("credit_artists", |table| {
            table.foreign_id("credit_id").constrained().cascade_on_delete();
            table.integer("position");
            table.foreign_id("artist_id").index().constrained().restrict_on_delete();
            table.text("join_phrase").nullable();
            table.primary(["credit_id", "position"]);
            table.check("credit_artists_position_check", col("position").ge(0));
        })
        .await
}
