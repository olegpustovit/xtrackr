use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::response::Redirect;
use axum::routing::{get, post};

use crate::handlers::{AppState, admin, assets, collect, webhook};

/// Request bodies above this are rejected with 413.
pub const BODY_LIMIT: usize = 64 * 1024;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/e", post(collect::events))
        .route("/i", post(collect::identify))
        .route("/webhook/order", post(webhook::order))
        .route("/api/login", post(admin::login))
        .route("/api/logout", post(admin::logout))
        .route("/api/sites", get(admin::sites))
        .route("/api/report", get(admin::report))
        .route("/x.js", get(assets::snippet))
        .route("/healthz", get(assets::health))
        // Relative, so it also works behind a path prefix.
        .route(
            "/dashboard",
            get(|| async { Redirect::permanent("dashboard/") }),
        )
        .route("/dashboard/", get(assets::index))
        .route("/dashboard/app.js", get(assets::app_js))
        .route("/dashboard/app.css", get(assets::app_css))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(state)
}
