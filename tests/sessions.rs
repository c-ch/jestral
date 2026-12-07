use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn guests_are_sent_to_sign_in(app: Application) {
    app.get("/releases").await.assert_redirect_to("/sign-in");
}

#[laravel::test]
async fn the_sign_in_page_renders(app: Application) {
    app.get("/sign-in").await.assert_ok().assert_inertia().component("Auth/SignIn");
}

#[laravel::test]
async fn users_sign_in_with_any_username_case(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { username: "Ada" }).await?;

    let response = app.post("/sign-in").form([("username", "ada"), ("password", "password")]).await;

    response.assert_redirect_to("/releases").assert_authenticated_as(&user);
    app.get("/releases")
        .with_cookies_from(&response)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Releases/Index");

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_is_an_error_on_the_username(app: Application) -> laravel::Result<()> {
    create!(User::factory() { username: "ada" }).await?;

    app.post("/sign-in")
        .form([("username", "ada"), ("password", "wrong")])
        .await
        .assert_invalid(&["username"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn sign_in_is_throttled_after_five_failures(app: Application) -> laravel::Result<()> {
    create!(User::factory() { username: "ada" }).await?;

    for _ in 0..5 {
        app.post("/sign-in").form([("username", "ada"), ("password", "wrong")]).await;
    }

    app.post("/sign-in")
        .form([("username", "ada"), ("password", "password")])
        .await
        .assert_invalid(&["username"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn signed_in_users_skip_the_sign_in_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/sign-in").acting_as(&user).await.assert_redirect_to("/releases");

    Ok(())
}

#[laravel::test]
async fn users_sign_out(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/sign-out").acting_as(&user).await.assert_redirect_to("/sign-in").assert_guest();

    Ok(())
}
