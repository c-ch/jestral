use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{InvalidInput, ValidRequest};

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

pub async fn store(auth: Auth<User>, sign_in: ValidRequest<SignIn>) -> laravel::Result<Redirect> {
    let limit = Limit::per_minute(5);
    let key = format!("login:{}|{}", sign_in.username.to_lowercase(), sign_in.request().ip());

    if let Err(too_many) = rate_limit::check(&key, limit).await? {
        let seconds = too_many.retry_after().as_millis().div_ceil(1_000).max(1);
        let message = format!("Too many sign-in attempts. Try again in {seconds} seconds.");

        return Err(InvalidInput::new().with("username", message).into());
    }

    if let Err(error) = auth.attempt(&sign_in.username, &sign_in.password).remember(true).await {
        rate_limit::hit(&key, limit).await?;

        if error.is::<InvalidInput>() {
            return Err(InvalidInput::new()
                .with("username", "Incorrect username or password.")
                .into());
        }

        return Err(error);
    }

    rate_limit::clear(&key).await?;

    Ok(Redirect::intended(releases::index, ()))
}

pub async fn destroy(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout_current_device().await?;

    Ok(Redirect::to("/sign-in"))
}
