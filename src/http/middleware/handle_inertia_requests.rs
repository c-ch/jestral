use laravel::inertia::{self, Props, props};
use laravel::prelude::*;

use crate::models::User;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let status = request.session()?.get::<String>("status");
        Ok(props! { user, status })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
