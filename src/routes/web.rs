use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::CacheHeaders;
use laravel::prelude::*;
use laravel::routing::resource;

use crate::http::handlers::{
    artists, listens, password, recordings, releases, scans, search, sessions, users,
};

pub fn routes(route: &mut Router) {
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/sign-in", sessions::create);
        route.post("/sign-in", sessions::store);
    });

    route.middleware(Authenticate).group(|route| {
        route.get("/", async || Redirect::to("/releases"));
        route.post("/sign-out", sessions::destroy);

        resource!(artists::{show});
        resource!(releases::{index, show});
        resource!(search::{index});
        // Versioned by the release's cover version in the URL.
        resource!(releases::cover)
            .single()
            .middleware(CacheHeaders::new().private().immutable().max_age(365.days()));
        resource!(recordings::stream).single();
        resource!(listens::{store});
        resource!(password).single();
        resource!(scans::{store});
        resource!(users::{store, update, destroy});
    });

    route.fallback(async || laravel::abort(404));
}
