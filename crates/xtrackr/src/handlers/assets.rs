//! Embedded static files: the snippet, the dashboard UI and the health check.
use axum::extract::Path;
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS};
use axum::response::{IntoResponse, Response};

static SNIPPET: &[u8] = include_bytes!("../../assets/x.js");
static INDEX: &[u8] = include_bytes!("../../ui/dist/index.html");
static APP_JS: &[u8] = include_bytes!("../../ui/dist/app.js");
static APP_CSS: &[u8] = include_bytes!("../../ui/dist/app.css");

const HEALTH: &str = concat!(r#"{"sha":""#, env!("XTRACKR_BUILD_SHA"), r#""}"#);

const JS: &str = "text/javascript; charset=utf-8";
/// Unhashed file names: revalidate on every load.
const DASHBOARD_CACHE: &str = "no-cache";

pub async fn snippet() -> Response {
    asset(SNIPPET, JS, "public, max-age=3600")
}

pub async fn index() -> Response {
    let mut res = asset(INDEX, "text/html; charset=utf-8", DASHBOARD_CACHE);
    res.headers_mut().insert(
        X_FRAME_OPTIONS,
        axum::http::HeaderValue::from_static("DENY"),
    );
    res
}

/// Client-side routes: any /dashboard/* path without a file extension.
pub async fn dashboard_path(Path(rest): Path<String>) -> Response {
    if rest
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'))
    {
        StatusCode::NOT_FOUND.into_response()
    } else {
        index().await
    }
}

pub async fn app_js() -> Response {
    asset(APP_JS, JS, DASHBOARD_CACHE)
}

pub async fn app_css() -> Response {
    asset(APP_CSS, "text/css; charset=utf-8", DASHBOARD_CACHE)
}

pub async fn health() -> Response {
    (
        [
            (CONTENT_TYPE, "application/json"),
            (CACHE_CONTROL, "no-store"),
        ],
        HEALTH,
    )
        .into_response()
}

fn asset(body: &'static [u8], content_type: &'static str, cache: &'static str) -> Response {
    (
        [
            (CONTENT_TYPE, content_type),
            (CACHE_CONTROL, cache),
            (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_is_json_with_sha() {
        let v: serde_json::Value = serde_json::from_str(HEALTH).unwrap();
        assert!(!v["sha"].as_str().unwrap().is_empty());
    }
}
