use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::rate_limit::Limit;

use crate::http::handlers::releases;
use crate::models::User;

#[laravel::input]
#[validate(anyone)]
pub struct SignIn {
    #[validate(required)]
    username: String,
    #[validate(required)]
    password: Password,
}

#[laravel::auth::page(login)]
pub async fn create() -> Page {
    inertia::render("Auth/SignIn", props! {})
}

pub async fn store(auth: Auth<User>, Valid(input): Valid<SignIn>) -> laravel::Result<Redirect> {
    auth.attempt(&input.username, &input.password)
        .remember(true)
        .throttle(Limit::per_minute(5))
        .await?;

    Ok(Redirect::intended(releases::index, ()))
}

pub async fn destroy(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout_current_device().await?;

    Ok(Redirect::to("/sign-in"))
}
