use app::jobs::ScanLibrary;
use app::models::User;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;

#[laravel::test]
async fn admins_start_a_scan(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let admin = User::factory().admin().create().await?;

    app.post("/scans").acting_as(&admin).form([("full", "true")]).await.assert_redirect();
    app.post("/scans").acting_as(&admin).await.assert_status(409);

    queue.assert_pushed_times::<ScanLibrary>(1);

    Ok(())
}

#[laravel::test]
async fn users_who_arent_admins_cant_scan_or_manage_users(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;

    app.post("/scans").acting_as(&user).await.assert_forbidden();
    app.post("/users")
        .acting_as(&user)
        .form([("username", "eve"), ("password", "password")])
        .await
        .assert_forbidden();

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn admins_manage_users(app: Application) -> laravel::Result<()> {
    let admin = User::factory().admin().create().await?;

    app.post("/users")
        .acting_as(&admin)
        .form([("username", "ada"), ("password", "correct horse")])
        .await
        .assert_redirect();
    let ada = User::query().filter(User::username.eq("ada")).first().await?.expect("created");
    app.post("/users")
        .acting_as(&admin)
        .form([("username", "ADA"), ("password", "correct horse")])
        .await
        .assert_invalid(&["username"]);

    app.patch(format!("/users/{}", ada.uuid))
        .acting_as(&admin)
        .form([("username", "ada"), ("is_admin", "true")])
        .await
        .assert_redirect();
    app.patch(format!("/users/{}", ada.uuid))
        .acting_as(&admin)
        .form([("username", "lovelace"), ("is_admin", "true")])
        .await
        .assert_redirect();
    let ada = User::find_or_fail(ada.id).await?;
    assert_eq!(ada.username, "lovelace");
    assert!(ada.is_admin);

    app.delete(format!("/users/{}", ada.uuid)).acting_as(&admin).await.assert_redirect();
    assert!(User::find(ada.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn the_last_admin_stays(app: Application) -> laravel::Result<()> {
    let admin = User::factory().admin().create().await?;

    app.patch(format!("/users/{}", admin.uuid))
        .acting_as(&admin)
        .form([("is_admin", "false")])
        .await
        .assert_invalid(&["is_admin"]);
    app.delete(format!("/users/{}", admin.uuid)).acting_as(&admin).await.assert_forbidden();

    assert!(User::find_or_fail(admin.id).await?.is_admin);

    Ok(())
}

#[laravel::test]
async fn users_change_their_password(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { username: "ada", password: "password" }).await?;

    app.put("/password")
        .acting_as(&user)
        .form([
            ("current_password", "wrong"),
            ("password", "new password"),
            ("password_confirmation", "new password"),
        ])
        .await
        .assert_invalid(&["current_password"]);
    app.put("/password")
        .acting_as(&user)
        .form([
            ("current_password", "password"),
            ("password", "new password"),
            ("password_confirmation", "new password"),
        ])
        .await
        .assert_redirect();

    app.post("/sign-in")
        .form([("username", "ada"), ("password", "new password")])
        .await
        .assert_authenticated_as(&user);

    Ok(())
}
