use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::from_fn_with_state;
use axum::response::Redirect;
use axum::routing::{delete, get, post};

use crate::handlers::{AppState, account, assets, auth, collect, report, webhook};

/// Request bodies above this are rejected with 413.
pub const BODY_LIMIT: usize = 64 * 1024;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/config", get(account::config))
        .route("/api/auth/signup", post(account::signup))
        .route("/api/auth/login", post(account::login))
        .route("/api/auth/logout", post(account::logout))
        .route("/api/me", get(account::me))
        .route("/api/me/password", post(account::password))
        .route("/api/me/oidc", delete(account::unlink_oidc))
        .route("/api/workspaces", post(account::create_workspace))
        .route("/api/workspaces/{id}/sites", post(account::add_site))
        .route(
            "/api/workspaces/{id}/sites/{host}",
            delete(account::remove_site),
        )
        .route(
            "/api/workspaces/{id}/members",
            get(account::members).post(account::add_member),
        )
        .route(
            "/api/workspaces/{id}/members/{user_id}",
            delete(account::remove_member),
        )
        .route(
            "/api/workspaces/{id}/webhook",
            post(account::rotate_webhook),
        )
        .route("/api/report", get(report::report));
    #[cfg(feature = "insights")]
    let api = api.merge(crate::insights::routes());
    let api = api.route_layer(from_fn_with_state(state.clone(), auth::csrf));

    let router = Router::new()
        .route("/e", post(collect::events))
        .route("/i", post(collect::identify))
        .route("/webhook/order", post(webhook::order))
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
        .route("/dashboard/{*path}", get(assets::dashboard_path))
        .merge(api);
    #[cfg(feature = "oidc")]
    let router = router
        .route("/auth/oidc/start", get(crate::handlers::oidc::start))
        .route("/auth/oidc/callback", get(crate::handlers::oidc::callback));
    router
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(state)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use tokio_util::sync::CancellationToken;
    use tokio_util::task::TaskTracker;
    use tower::ServiceExt;
    use xtrackr_core::components::account::{Accounts, SiteDirectory};
    use xtrackr_core::components::event::{Ingest, IngestConfig};
    use xtrackr_core::components::identity::{IdentifierHasher, Identity};

    use super::*;
    use crate::config::PublicUrl;
    use crate::handlers::App;
    use crate::handlers::auth::IdCookie;

    const KEY: &[u8] = b"0123456789abcdef0123456789abcdef";

    /// Router over a lazy pool: these requests are answered before any database or account call.
    fn app() -> Router {
        app_with(sqlx::PgPool::connect_lazy("postgres://localhost/unused").unwrap())
    }

    pub(crate) fn app_with(pool: sqlx::PgPool) -> Router {
        let tracker = TaskTracker::new();
        let ingest = Ingest::spawn(
            pool.clone(),
            IngestConfig {
                queue: 1,
                batch: 1,
                flush: Duration::from_secs(1),
            },
            &tracker,
            CancellationToken::new(),
        );
        router(Arc::new(App {
            #[cfg(feature = "insights")]
            insights: crate::insights::Insights::new(
                pool.clone(),
                xtrackr_insights::capture::WriterConfig {
                    queue: 1,
                    batch: 1,
                    flush: Duration::from_secs(1),
                },
                None,
                None,
            ),
            accounts: Accounts::new(pool.clone()),
            identity: Identity::new(pool.clone(), IdentifierHasher::new(KEY), None),
            pool,
            ingest,
            sites: SiteDirectory::default(),
            tracker,
            id_cookie: IdCookie::new(400, None).unwrap(),
            public: PublicUrl {
                base: "https://xt.example.com".into(),
                origin: "https://xt.example.com".into(),
            },
            signup_open: false,
            session_days: 30,
            #[cfg(feature = "oidc")]
            oidc: None,
        }))
    }

    async fn call(
        method: &str,
        uri: &str,
        headers: &[(&str, &str)],
    ) -> (StatusCode, String, Option<String>) {
        let mut req = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = app()
            .oneshot(req.body(Body::from("{}")).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let cookie = res
            .headers()
            .get("set-cookie")
            .map(|v| v.to_str().unwrap().to_owned());
        let body = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap(), cookie)
    }

    const JSON: (&str, &str) = ("content-type", "application/json");

    #[tokio::test]
    async fn config_without_oidc() {
        let (s, body, _) = call("GET", "/api/config", &[]).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(body, r#"{"oidc":null,"signup":false}"#);
    }

    #[tokio::test]
    async fn signed_out_is_401_json() {
        let (s, body, _) = call("GET", "/api/me", &[]).await;
        assert_eq!(
            (s, body.as_str()),
            (StatusCode::UNAUTHORIZED, r#"{"error":"not signed in"}"#)
        );
        let (s, _, _) = call(
            "GET",
            "/api/report?site=a.com&from=2026-12-01&to=2026-12-02",
            &[("cookie", "xt_session=")],
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
        let (s, _, _) = call(
            "POST",
            "/api/workspaces",
            &[JSON, ("origin", "https://xt.example.com")],
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn csrf_guard_runs_before_handlers() {
        let (s, body, _) = call("POST", "/api/workspaces", &[("content-type", "text/plain")]).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        assert!(body.contains("application/json"));
        let (s, body, _) = call(
            "DELETE",
            "/api/me/oidc",
            &[JSON, ("origin", "https://evil.com")],
        )
        .await;
        assert_eq!(
            (s, body.as_str()),
            (StatusCode::FORBIDDEN, r#"{"error":"cross-origin request"}"#)
        );
        let (s, _, _) = call("POST", "/api/auth/logout", &[]).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn closed_signup_and_logout() {
        let (s, body, _) = call("POST", "/api/auth/signup", &[JSON]).await;
        assert_eq!(
            (s, body.as_str()),
            (StatusCode::FORBIDDEN, r#"{"error":"signup is closed"}"#)
        );
        let (s, _, cookie) = call("POST", "/api/auth/logout", &[JSON]).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
        assert!(cookie.unwrap().starts_with("xt_session=; Max-Age=0"));
    }

    #[tokio::test]
    async fn webhook_needs_a_bearer_token() {
        for h in [
            &[][..],
            &[("authorization", "Basic abc")],
            &[("authorization", "Bearer ")],
        ] {
            let (s, _, _) = call("POST", "/webhook/order", h).await;
            assert_eq!(s, StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn dashboard_spa_routing() {
        for path in [
            "/dashboard/",
            "/dashboard/settings",
            "/dashboard/w/1/members",
        ] {
            let (s, body, _) = call("GET", path, &[]).await;
            assert_eq!(s, StatusCode::OK, "{path}");
            assert!(
                body.contains("<html") || body.contains("<!doctype") || body.contains("<!DOCTYPE"),
                "{path}"
            );
        }
        assert_eq!(
            call("GET", "/dashboard/app.js", &[]).await.0,
            StatusCode::OK
        );
        assert_eq!(
            call("GET", "/dashboard/x/logo.png", &[]).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call("GET", "/dashboard", &[]).await.0,
            StatusCode::PERMANENT_REDIRECT
        );
    }

    #[tokio::test]
    async fn removed_and_unknown_routes() {
        for (m, p) in [
            ("POST", "/api/login"),
            ("POST", "/api/logout"),
            ("GET", "/api/sites"),
            ("GET", "/api/nope"),
        ] {
            assert_eq!(call(m, p, &[JSON]).await.0, StatusCode::NOT_FOUND, "{p}");
        }
        // OIDC configured off: its routes answer 404.
        assert_eq!(
            call("GET", "/auth/oidc/start", &[]).await.0,
            StatusCode::NOT_FOUND
        );
    }
}
