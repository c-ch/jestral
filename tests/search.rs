use app::models::{Artist, Credit, CreditArtist, Recording, Release, Role, User};
use laravel::model::{create, joined};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn artist(name: &str) -> laravel::Result<Artist> {
    create!(Artist { uuid: Artist::uuid_for(name), name }).await
}

async fn credit_to(credit: &Credit, artists: &[&Artist]) -> laravel::Result<()> {
    for (position, artist) in (0_i64..).zip(artists) {
        credit.artists().attach((*artist, joined!(CreditArtist { position }))).await?;
    }
    Ok(())
}

fn field<'a>(items: &'a [Value], key: &str) -> Vec<&'a str> {
    items.iter().map(|item| item[key].as_str().unwrap_or_default()).collect()
}

#[laravel::test]
async fn guests_get_a_401_as_json(app: Application) -> laravel::Result<()> {
    app.get("/search?q=blue").header("Accept", "application/json").await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn a_blank_query_returns_no_sections(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    artist("Miles Davis").await?;
    let release = create!(Release::factory() { title: "Kind of Blue" }).await?;
    create!(Recording::factory() { release: &release, title: "Blue in Green" }).await?;

    for url in ["/search", "/search?q=%20%20"] {
        app.get(url)
            .acting_as(&user)
            .header("Accept", "application/json")
            .await
            .assert_ok()
            .assert_exact_json(json!({
                "q": "",
                "recordings": null,
                "releases": null,
                "artists": null,
            }));
    }

    Ok(())
}

#[laravel::test]
async fn search_matches_all_three_sections_in_order_with_relations(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let blue_note = artist("Blue Note All-Stars").await?;
    let blue_man = artist("blue man group").await?;
    let miles = artist("Miles Davis").await?;

    let kind_of_blue = create!(Release::factory() { title: "Kind of Blue" }).await?;
    let release_credit = create!(kind_of_blue.credits() {
        role: Role::AlbumArtist,
        name: "Miles Davis & Blue Note All-Stars",
    })
    .await?;
    credit_to(&release_credit, &[&miles, &blue_note]).await?;
    create!(Release::factory() { title: "Blue Train" }).await?;
    create!(Release::factory() { title: "Sketches of Spain" }).await?;

    let recording =
        create!(Recording::factory() { release: &kind_of_blue, title: "Blue in Green" }).await?;
    let recording_credit = create!(recording.credits() {
        role: Role::Artist,
        name: "Miles Davis",
    })
    .await?;
    credit_to(&recording_credit, &[&miles]).await?;
    create!(Recording::factory() { release: &kind_of_blue, title: "All Blues" }).await?;
    create!(Recording::factory() { release: &kind_of_blue, title: "So What" }).await?;

    let body: Value = app
        .get("/search?q=%20blue%20")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();

    assert_eq!(body["q"], "blue");

    let artists = body["artists"]["data"].as_array().unwrap();
    assert_eq!(field(artists, "name"), ["blue man group", "Blue Note All-Stars"]);
    assert_eq!(artists[0]["id"], blue_man.uuid.to_string());

    let releases = body["releases"]["data"].as_array().unwrap();
    assert_eq!(field(releases, "title"), ["Blue Train", "Kind of Blue"]);
    assert!(releases[1]["cover_version"].is_i64());
    assert!(releases[1]["credits"][0].get("release_id").is_none());
    assert_eq!(releases[1]["credits"][0]["name"], "Miles Davis & Blue Note All-Stars");
    assert_eq!(
        field(releases[1]["credits"][0]["artists"].as_array().unwrap(), "name"),
        ["Miles Davis", "Blue Note All-Stars"]
    );

    let recordings = body["recordings"]["data"].as_array().unwrap();
    assert_eq!(field(recordings, "title"), ["All Blues", "Blue in Green"]);
    assert_eq!(recordings[1]["id"], recording.uuid.to_string());
    assert_eq!(recordings[1]["credits"][0]["name"], "Miles Davis");
    assert_eq!(recordings[1]["credits"][0]["artists"][0]["name"], "Miles Davis");
    assert_eq!(recordings[1]["release"]["id"], kind_of_blue.uuid.to_string());
    assert!(recordings[1]["release"]["cover_version"].is_i64());
    assert!(recordings[1]["credits"][0].get("recording_id").is_none());
    assert_eq!(recordings[1]["release"]["credits"][0]["name"], "Miles Davis & Blue Note All-Stars");

    Ok(())
}

#[laravel::test]
async fn missing_recordings_are_included(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let mixed = create!(Release::factory() { title: "Echo One" }).await?;
    create!(Recording::factory() { release: &mixed, title: "Echo Present" }).await?;
    create!(Recording::factory() {
        release: &mixed,
        title: "Echo Missing",
        missing_since: Some(laravel::now()),
    })
    .await?;

    let all_missing = create!(Release::factory() { title: "Echo Two" }).await?;
    create!(Recording::factory() {
        release: &all_missing,
        title: "Echo Gone",
        missing_since: Some(laravel::now()),
    })
    .await?;

    let body: Value = app
        .get("/search?q=echo")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();

    assert_eq!(
        field(body["recordings"]["data"].as_array().unwrap(), "title"),
        ["Echo Gone", "Echo Missing", "Echo Present"]
    );
    assert_eq!(
        field(body["releases"]["data"].as_array().unwrap(), "title"),
        ["Echo One", "Echo Two"]
    );

    Ok(())
}

#[laravel::test]
async fn each_section_paginates_independently_and_preserves_query_params(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let holder = create!(Release::factory() { title: "Unrelated" }).await?;

    for i in 1..=12 {
        let label = format!("Match {i:02}");
        artist(&label).await?;
        create!(Release::factory() { title: &label }).await?;
        create!(Recording::factory() { release: &holder, title: &label }).await?;
    }

    let body: Value = app
        .get("/search?q=match&artists=2&recordings=2")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();

    assert_eq!(body["artists"]["current_page"], 2);
    assert!(body["artists"]["next_page_url"].is_null());
    assert_eq!(
        field(body["artists"]["data"].as_array().unwrap(), "name"),
        ["Match 09", "Match 10", "Match 11", "Match 12"]
    );
    let artists_prev = body["artists"]["prev_page_url"].as_str().unwrap();
    assert!(
        artists_prev.contains("q=match")
            && artists_prev.contains("artists=1")
            && artists_prev.contains("recordings=2")
    );

    assert_eq!(body["releases"]["current_page"], 1);
    assert!(body["releases"]["prev_page_url"].is_null());
    assert_eq!(body["releases"]["data"].as_array().unwrap().len(), 8);
    let releases_next = body["releases"]["next_page_url"].as_str().unwrap();
    assert!(
        releases_next.contains("q=match")
            && releases_next.contains("artists=2")
            && releases_next.contains("releases=2")
            && releases_next.contains("recordings=2")
    );

    assert_eq!(body["recordings"]["current_page"], 2);
    assert!(body["recordings"]["next_page_url"].is_null());
    assert_eq!(
        field(body["recordings"]["data"].as_array().unwrap(), "title"),
        ["Match 11", "Match 12"]
    );
    let recordings_prev = body["recordings"]["prev_page_url"].as_str().unwrap();
    assert!(
        recordings_prev.contains("q=match")
            && recordings_prev.contains("artists=2")
            && recordings_prev.contains("recordings=1")
    );

    Ok(())
}

#[laravel::test]
async fn section_parameter_returns_only_the_requested_section(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let holder = create!(Release::factory() { title: "Unrelated" }).await?;

    for i in 1..=12 {
        let label = format!("Match {i:02}");
        artist(&label).await?;
        create!(Release::factory() { title: &label }).await?;
        create!(Recording::factory() { release: &holder, title: &label }).await?;
    }

    let recordings: Value = app
        .get("/search?q=match&recordings=2&section=recordings")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();
    assert_eq!(
        field(recordings["recordings"]["data"].as_array().unwrap(), "title"),
        ["Match 11", "Match 12"]
    );
    assert!(recordings["releases"].is_null());
    assert!(recordings["artists"].is_null());

    let releases: Value = app
        .get("/search?q=match&releases=2&section=releases")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();
    assert_eq!(
        field(releases["releases"]["data"].as_array().unwrap(), "title"),
        ["Match 09", "Match 10", "Match 11", "Match 12"]
    );
    assert!(releases["recordings"].is_null());
    assert!(releases["artists"].is_null());

    let artists: Value = app
        .get("/search?q=match&artists=2&section=artists")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();
    assert_eq!(
        field(artists["artists"]["data"].as_array().unwrap(), "name"),
        ["Match 09", "Match 10", "Match 11", "Match 12"]
    );
    assert!(artists["recordings"].is_null());
    assert!(artists["releases"].is_null());

    let fallback: Value = app
        .get("/search?q=match&section=unknown")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .json();
    assert!(fallback["recordings"].is_object());
    assert!(fallback["releases"].is_object());
    assert!(fallback["artists"].is_object());

    Ok(())
}
