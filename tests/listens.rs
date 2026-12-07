use app::models::{Listen, Recording, User};
use laravel::str;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

fn listen(recording: &Recording, started_at: &str, played_seconds: i64) -> serde_json::Value {
    json!({
        "recording_id": recording.uuid,
        "started_at": started_at,
        "played_seconds": played_seconds,
    })
}

fn ago(minutes: i64) -> String {
    (laravel::now() - minutes.minutes()).timestamp().to_string()
}

#[laravel::test]
async fn a_listen_is_recorded_once(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let recording = Recording::factory().create().await?;
    let started_at = ago(10);

    for _ in 0..2 {
        app.post("/listens")
            .acting_as(&user)
            .header("accept", "application/json")
            .json(listen(&recording, &started_at, 300))
            .await
            .assert_no_content();
    }

    let listens = Listen::query().get().await?;
    assert_eq!(listens.len(), 1);
    assert_eq!(listens[0].user_id, user.id);

    Ok(())
}

#[laravel::test]
async fn a_short_play_is_ignored(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let recording = Recording::factory().create().await?;

    app.post("/listens")
        .acting_as(&user)
        .header("accept", "application/json")
        .json(listen(&recording, &ago(10), 5))
        .await
        .assert_no_content();

    assert_eq!(Listen::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn impossible_listens_are_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let recording = Recording::factory().create().await?;
    let in_the_future = (laravel::now() + 1.hours()).timestamp().to_string();

    let post = async |body| {
        app.post("/listens").acting_as(&user).header("accept", "application/json").json(body).await
    };
    post(listen(&recording, &in_the_future, 0)).await.assert_invalid(&["started_at"]);
    post(listen(&recording, &ago(1), 3600)).await.assert_invalid(&["played_seconds"]);
    post(json!({ "recording_id": str::uuid(), "started_at": ago(1), "played_seconds": 1 }))
        .await
        .assert_not_found();

    assert_eq!(Listen::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn guests_get_a_401_as_json(app: Application) {
    app.post("/listens")
        .header("accept", "application/json")
        .json(json!({}))
        .await
        .assert_status(401);
}
