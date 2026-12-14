use laravel::foundation::ApplicationBuilder;
use laravel::http::Redirect;
use laravel::http::middleware::TokenMismatch;
use laravel::{Application, inertia, model};

use crate::config::music::Music;
use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;
use crate::services::CoverCache;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_services(|app| {
            app.singleton(async |app| {
                let music_dir = app.config().section::<Music>().dir.0.clone();

                Ok(CoverCache::new(music_dir))
            });
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(routes::web::routes).health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
        .with_errors(|errors, _| {
            errors.render(|_: &TokenMismatch, request, _| {
                if request.header("X-Inertia").is_some() {
                    return Some(
                        Redirect::back()
                            .status(303)
                            .with("status", "The page expired. Please try again."),
                    );
                }

                None
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
