use laravel::hash::Password;
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};

use crate::models::{User, UserChanges, UserPolicy};

#[laravel::input]
#[validate(authorize(UserPolicy::create))]
pub struct StoreUser {
    #[validate(required, max_length(255), unique(User::username))]
    username: String,
    #[validate(required, password)]
    password: Password,
    #[serde(default)]
    is_admin: bool,
}

#[laravel::input]
#[validate(authorize(UserPolicy::update, route("user")))]
pub struct UpdateUser {
    #[validate(required, max_length(255), unique(User::username, ignore = route("user")))]
    username: Sometimes<String>,
    #[validate(required, password)]
    password: Sometimes<Password>,
    is_admin: Sometimes<bool>,
}

pub async fn store(Valid(input): Valid<StoreUser>) -> laravel::Result<Redirect> {
    if User::register(&input.username, &input.password, input.is_admin).await?.is_err() {
        invalid!(username => "The username has already been taken.");
    }

    Ok(Redirect::back())
}

pub async fn update(
    mut target: User,
    Valid(input): Valid<UpdateUser>,
) -> laravel::Result<Redirect> {
    let changes = UserChanges {
        username: match &input.username {
            Sometimes::Present(username) => Some(username.as_str()),
            Sometimes::Missing => None,
        },
        password: match &input.password {
            Sometimes::Present(password) => Some(password),
            Sometimes::Missing => None,
        },
        is_admin: match input.is_admin {
            Sometimes::Present(is_admin) => Some(is_admin),
            Sometimes::Missing => None,
        },
    };
    if target.apply_changes(changes).await?.is_err() {
        invalid!(is_admin => "The last admin has to stay an admin.");
    }

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, target: User) -> laravel::Result<Redirect> {
    user.authorize(UserPolicy::delete, &target).await?;
    if target.remove().await?.is_err() {
        return Err(laravel::abort_with(403, "The last admin can't be deleted."));
    }

    Ok(Redirect::back())
}
