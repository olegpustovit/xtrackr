//! Insights module wiring (feature `insights`, docs/insights.md): the capture hook for POST /e,
//! the /api/insights routes, the workspace IP setting, retention and the shutdown drain.
//! Nothing outside this file reads client IP headers.
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::header::{
    ACCEPT_LANGUAGE, AsHeaderName, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, USER_AGENT,
};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use subtle::ConstantTimeEq;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use xtrackr_core::components::account::{Role, User};
use xtrackr_insights::capture::{self, Config as WriterConfig, Writer};
use xtrackr_insights::geo::Geo;
use xtrackr_insights::query::{self, QueryError};
use xtrackr_insights::settings::{self, IpMode};

use crate::handlers::account::{Param, json};
use crate::handlers::auth::SignedIn;
use crate::handlers::collect::{RawEvent, timestamp};
use crate::handlers::{ApiError, App, AppState, parse};

const PROXY_KEY: &str = "x-xtrackr-proxy-key";
const CLIENT_IP: &str = "x-xtrackr-client-ip";
const CF_IP: &str = "cf-connecting-ip";
const EVENTS_LIMIT: u32 = 200;

pub struct Insights {
    writer: Writer,
    tracker: TaskTracker,
    stop: CancellationToken,
    geo: Option<Geo>,
    /// SHA-256 of XTRACKR_PROXY_KEY, so the constant-time compare is over equal lengths.
    proxy_key: Option<[u8; 32]>,
    /// Tenant -> IP mode for the hot path: filled on a tenant's first event, updated by PUT.
    /// shortcut: per process; with several server instances a PUT reaches the others only after a restart.
    ip_modes: RwLock<HashMap<i64, IpMode>>,
    /// Contexts dropped because the insights queue was full or closed.
    dropped: AtomicU64,
}

impl Insights {
    /// Spawn the writer. A missing or unreadable geo database means no geo.
    pub fn new(
        pool: PgPool,
        config: WriterConfig,
        proxy_key: Option<&str>,
        geo_db: Option<&Path>,
    ) -> Self {
        let tracker = TaskTracker::new();
        let stop = CancellationToken::new();
        let writer = Writer::spawn(pool, config, &tracker, stop.clone());
        let geo = // SAFETY: each Aquifer release is a fresh directory; deploys never rewrite a live file.
        geo_db.and_then(|path| match unsafe { Geo::open(path) } {
            Ok(geo) => Some(geo),
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "geo database not loaded");
                None
            }
        });
        Self {
            writer,
            tracker,
            stop,
            geo,
            proxy_key: proxy_key.map(|k| Sha256::digest(k.as_bytes()).into()),
            ip_modes: RwLock::default(),
            dropped: AtomicU64::new(0),
        }
    }

    /// Stop the writer once it has written what is queued.
    pub async fn drain(&self, timeout: Duration) {
        self.stop.cancel();
        self.tracker.close();
        if tokio::time::timeout(timeout, self.tracker.wait())
            .await
            .is_err()
        {
            tracing::warn!("insights writer did not finish within {timeout:?}");
        }
        let dropped = self.dropped.load(Ordering::Relaxed);
        if dropped > 0 {
            tracing::warn!(dropped, "insights contexts dropped on a full queue");
        }
    }

    fn cached_mode(&self, tenant: i64) -> Option<IpMode> {
        let modes = self.ip_modes.read().unwrap_or_else(PoisonError::into_inner);
        modes.get(&tenant).copied()
    }

    /// One settings read per tenant per process; a failed read stores no IP and is retried next time.
    async fn ip_mode(&self, pool: &PgPool, tenant: i64) -> IpMode {
        if let Some(mode) = self.cached_mode(tenant) {
            return mode;
        }
        match settings::get(pool, tenant).await {
            // A PUT that raced this read already cached the newer value: keep it.
            Ok(mode) => *self
                .ip_modes
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(tenant)
                .or_insert(mode),
            Err(e) => {
                tracing::error!(error = %e, "read insights settings failed");
                IpMode::Off
            }
        }
    }

    /// From x-xtrackr-client-ip when the proxy key matches, else cf-connecting-ip; never the socket.
    /// shortcut: cf-connecting-ip is trusted as given; upgrade by restricting the origin to Cloudflare IP ranges.
    fn client_ip(&self, headers: &HeaderMap) -> Option<IpAddr> {
        let trusted = self.proxy_key.as_ref().is_some_and(|key| {
            headers.get(PROXY_KEY).is_some_and(|v| {
                bool::from(
                    Sha256::digest(v.as_bytes())
                        .as_slice()
                        .ct_eq(key.as_slice()),
                )
            })
        });
        header(headers, if trusted { CLIENT_IP } else { CF_IP })?
            .trim()
            .parse()
            .ok()
    }

    /// Budget: zero allocations per event (test below). A full queue drops the context, never the event.
    fn submit(
        &self,
        ip_mode: IpMode,
        site: &str,
        headers: &HeaderMap,
        consent: bool,
        now: DateTime<Utc>,
        events: &[RawEvent<'_>],
    ) {
        let ip = self.client_ip(headers);
        let user_agent = header(headers, USER_AGENT).unwrap_or("");
        let accept_language = header(headers, ACCEPT_LANGUAGE).unwrap_or("");
        for raw in events {
            let context = capture::build(
                raw.id,
                site,
                timestamp(raw.t, now),
                user_agent,
                accept_language,
                ip,
                ip_mode,
                consent,
                raw.sw
                    .and_then(|w| i16::try_from(w).ok())
                    .filter(|w| *w > 0),
                raw.ut.as_deref(),
                raw.ux.as_deref(),
                self.geo.as_ref(),
            );
            if self.writer.try_submit(context).is_err() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn header(headers: &HeaderMap, name: impl AsHeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

/// The hook in POST /e, after the core accepted the events. Never fails the request.
pub async fn capture(
    app: &App,
    tenant: i64,
    site: &str,
    headers: &HeaderMap,
    consent: bool,
    now: DateTime<Utc>,
    events: &[RawEvent<'_>],
) {
    let mode = app.insights.ip_mode(&app.pool, tenant).await;
    app.insights
        .submit(mode, site, headers, consent, now, events);
}

/// Mounted under the /api CSRF guard.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/insights/query", post(run_query))
        .route("/api/insights/query.csv", post(query_csv))
        .route("/api/insights/realtime", get(realtime))
        .route("/api/insights/funnel", post(funnel))
        .route("/api/insights/events", get(events))
        .route("/api/insights/meta", get(meta))
        .route(
            "/api/workspaces/{id}/insights",
            get(get_settings).put(put_settings),
        )
}

impl From<QueryError> for ApiError {
    fn from(e: QueryError) -> Self {
        match e {
            QueryError::Invalid(m) => Self::BadRequest(m),
            e => Self::internal("insights query", e),
        }
    }
}

/// The lower-case host when it belongs to one of the user's workspaces; 404 otherwise (as /api/report).
async fn site_access(app: &App, user: &User, site: &str) -> Result<String, ApiError> {
    let site = site.trim().to_ascii_lowercase();
    app.accounts
        .site_tenant_for_user(user.id, &site)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(site)
}

async fn run_query(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    body: Bytes,
) -> Result<Response, ApiError> {
    let mut q: query::Query = parse(&body)?;
    q.site = site_access(&app, &user, &q.site).await?;
    Ok(json(StatusCode::OK, query::run(&app.pool, &q).await?))
}

async fn query_csv(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    body: Bytes,
) -> Result<Response, ApiError> {
    let mut q: query::Query = parse(&body)?;
    q.site = site_access(&app, &user, &q.site).await?;
    let csv = query::csv(&app.pool, &q).await?;
    Ok((
        [
            (CONTENT_TYPE, "text/csv; charset=utf-8"),
            (CONTENT_DISPOSITION, "attachment; filename=\"insights.csv\""),
            (CACHE_CONTROL, "no-store"),
        ],
        csv,
    )
        .into_response())
}

#[derive(Deserialize)]
struct SiteParam {
    site: String,
}

async fn realtime(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    q: Result<Query<SiteParam>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(p) = q.map_err(|_| ApiError::BadRequest("expected site"))?;
    let site = site_access(&app, &user, &p.site).await?;
    Ok(json(
        StatusCode::OK,
        query::realtime(&app.pool, &site).await?,
    ))
}

async fn funnel(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    body: Bytes,
) -> Result<Response, ApiError> {
    let mut f: query::Funnel = parse(&body)?;
    f.site = site_access(&app, &user, &f.site).await?;
    Ok(json(StatusCode::OK, query::funnel(&app.pool, &f).await?))
}

#[derive(Deserialize)]
struct EventsParams {
    site: String,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    before: Option<i64>,
    limit: Option<u32>,
}

/// Filters come as repeated `f=dim:op:value`, as in the dashboard URL.
async fn events(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    q: Result<Query<EventsParams>, QueryRejection>,
    pairs: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(p) = q.map_err(|_| ApiError::BadRequest("expected site, from and to (RFC 3339)"))?;
    let Query(pairs) = pairs.map_err(|_| ApiError::BadRequest("invalid query string"))?;
    let filters = pairs
        .iter()
        .filter(|(k, _)| k == "f")
        .map(|(_, v)| query::Filter::parse(v))
        .collect::<Result<Vec<_>, _>>()?;
    let site = site_access(&app, &user, &p.site).await?;
    let limit = p.limit.unwrap_or(EVENTS_LIMIT);
    let page = query::events(&app.pool, &site, p.from, p.to, p.before, limit, &filters).await?;
    Ok(json(StatusCode::OK, page))
}

async fn meta(SignedIn(_): SignedIn) -> Response {
    json(StatusCode::OK, query::meta())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Off,
    Truncated,
    Full,
}

#[derive(Serialize, Deserialize)]
struct Settings {
    ip_mode: Mode,
}

async fn get_settings(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param(tenant): Param<i64>,
) -> Result<Response, ApiError> {
    app.accounts
        .role(user.id, tenant)
        .await?
        .ok_or(ApiError::NotFound)?;
    let ip_mode = match settings::get(&app.pool, tenant)
        .await
        .map_err(|e| ApiError::internal("read insights settings", e))?
    {
        IpMode::Off => Mode::Off,
        IpMode::Truncated => Mode::Truncated,
        IpMode::Full => Mode::Full,
    };
    Ok(json(StatusCode::OK, Settings { ip_mode }))
}

async fn put_settings(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    Param(tenant): Param<i64>,
    body: Bytes,
) -> Result<Response, ApiError> {
    match app.accounts.role(user.id, tenant).await? {
        None => return Err(ApiError::NotFound),
        Some(Role::Member) => return Err(ApiError::Forbidden("only owners can change this")),
        Some(Role::Owner) => {}
    }
    let b: Settings = parse(&body)?;
    let mode = match b.ip_mode {
        Mode::Off => IpMode::Off,
        Mode::Truncated => IpMode::Truncated,
        Mode::Full => IpMode::Full,
    };
    settings::set(&app.pool, tenant, mode)
        .await
        .map_err(|e| ApiError::internal("write insights settings", e))?;
    app.insights
        .ip_modes
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(tenant, mode);
    Ok(json(StatusCode::OK, b))
}

#[cfg(test)]
mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    use axum::body::{Body, to_bytes};
    use axum::http::{HeaderValue, Request};
    use tower::ServiceExt;
    use xtrackr_core::components::account::Accounts;

    use super::*;
    use crate::routes::tests::app_with;

    /// Counts this thread's allocations, for the zero-allocation budget of the capture path.
    struct Counting;

    thread_local! {
        static ALLOCS: Cell<usize> = const { Cell::new(0) };
    }

    fn count() {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
    }

    fn allocs() -> usize {
        ALLOCS.with(Cell::get)
    }

    // SAFETY: forwards to the system allocator unchanged.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count();
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            count();
            unsafe { System.realloc(ptr, layout, size) }
        }
    }

    #[global_allocator]
    static GLOBAL: Counting = Counting;

    const KEY: &str = "proxy-secret";

    fn insights(queue: usize) -> Insights {
        Insights::new(
            PgPool::connect_lazy("postgres://localhost/unused").unwrap(),
            WriterConfig {
                queue,
                batch: queue,
                flush: Duration::from_secs(1),
            },
            Some(KEY),
            None,
        )
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    fn ip(s: &str) -> Option<IpAddr> {
        Some(s.parse().unwrap())
    }

    #[tokio::test]
    async fn client_ip_trust_rules() {
        let ins = insights(1);
        let proxied = [
            (PROXY_KEY, KEY),
            (CLIENT_IP, "203.0.113.7"),
            (CF_IP, "198.51.100.1"),
        ];
        assert_eq!(ins.client_ip(&headers(&proxied)), ip("203.0.113.7"));
        assert_eq!(
            ins.client_ip(&headers(&[(PROXY_KEY, KEY), (CLIENT_IP, " 2001:db8::1 ")])),
            ip("2001:db8::1")
        );
        // Wrong or missing key: the claimed client IP is ignored.
        let spoofed = [
            (PROXY_KEY, "guess"),
            (CLIENT_IP, "203.0.113.7"),
            (CF_IP, "198.51.100.1"),
        ];
        assert_eq!(ins.client_ip(&headers(&spoofed)), ip("198.51.100.1"));
        assert_eq!(ins.client_ip(&headers(&[(CLIENT_IP, "203.0.113.7")])), None);
        assert_eq!(
            ins.client_ip(&headers(&[(CF_IP, "198.51.100.1")])),
            ip("198.51.100.1")
        );
        assert_eq!(ins.client_ip(&headers(&[(CF_IP, "not-an-ip")])), None);
        assert_eq!(ins.client_ip(&HeaderMap::new()), None);
        // No key configured: never trust the proxy headers.
        let open = Insights::new(
            PgPool::connect_lazy("postgres://localhost/unused").unwrap(),
            WriterConfig {
                queue: 1,
                batch: 1,
                flush: Duration::from_secs(1),
            },
            None,
            None,
        );
        assert_eq!(open.client_ip(&headers(&proxied[..2])), None);
    }

    fn batch(n: usize) -> String {
        let one = r#"{"id":"67e55044-10b1-426f-9247-bb680e5fe0c8","t":1733580000000,"n":"pageview","p":"/a","sw":1280,"ut":"shoes","ux":"banner"}"#;
        format!("[{}]", vec![one; n].join(","))
    }

    #[tokio::test]
    async fn capture_path_does_not_allocate_per_event() {
        let ins = insights(64);
        let h = headers(&[
            (PROXY_KEY, KEY),
            (CLIENT_IP, "203.0.113.7"),
            (
                "user-agent",
                "Mozilla/5.0 (X11; Linux x86_64) Firefox/133.0",
            ),
            ("accept-language", "de-DE,de;q=0.9"),
        ]);
        let warm = batch(1);
        let warm: Vec<RawEvent> = serde_json::from_str(&warm).unwrap();
        let body = batch(20);
        let events: Vec<RawEvent> = serde_json::from_str(&body).unwrap();
        ins.ip_modes.write().unwrap().insert(7, IpMode::Full);
        let now = Utc::now();
        ins.submit(IpMode::Full, "a.test", &h, true, now, &warm);

        let before = allocs();
        let mode = ins.cached_mode(7).unwrap();
        ins.submit(mode, "a.test", &h, true, now, &events);
        assert_eq!(allocs() - before, 0, "allocations for 20 events");
        // The counter itself works.
        drop(std::hint::black_box(Vec::<u8>::with_capacity(8)));
        assert_eq!(allocs() - before, 1);
        assert_eq!(ins.dropped.load(Ordering::Relaxed), 0);

        // A full queue drops contexts and counts them.
        let tiny = insights(1);
        tiny.submit(mode, "a.test", &h, true, now, &events);
        assert_eq!(tiny.dropped.load(Ordering::Relaxed), 19);
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        cookie: &str,
        body: &str,
    ) -> (StatusCode, String) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("cookie", cookie)
            .body(Body::from(body.to_owned()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let body = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn routes_need_sign_in_and_csrf() {
        let app = app_with(PgPool::connect_lazy("postgres://localhost/unused").unwrap());
        for (m, p) in [
            ("POST", "/api/insights/query"),
            ("POST", "/api/insights/query.csv"),
            ("GET", "/api/insights/realtime?site=a.test"),
            ("POST", "/api/insights/funnel"),
            ("GET", "/api/insights/events?site=a.test"),
            ("GET", "/api/insights/meta"),
            ("GET", "/api/workspaces/1/insights"),
            ("PUT", "/api/workspaces/1/insights"),
        ] {
            assert_eq!(
                call(&app, m, p, "", "{}").await.0,
                StatusCode::UNAUTHORIZED,
                "{p}"
            );
        }
        let req = Request::builder()
            .method("PUT")
            .uri("/api/workspaces/1/insights")
            .header("content-type", "text/plain")
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(
            app.oneshot(req).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }

    #[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
    async fn routes_check_access_and_input(pool: PgPool) {
        xtrackr_insights::migrate(&pool).await.unwrap();
        let accounts = Accounts::new(pool.clone());
        let now = Utc::now();
        let iss = "https://id.example.test";
        let owner = accounts
            .sign_up_external("o@a.test", iss, "o", "W", now)
            .await
            .unwrap();
        let tenant = accounts.workspaces(owner.id).await.unwrap()[0].id;
        accounts
            .add_site(owner.id, tenant, "a.test", now)
            .await
            .unwrap();
        let other = accounts
            .sign_up_external("m@a.test", iss, "m", "M", now)
            .await
            .unwrap();
        let session = |id| {
            let accounts = accounts.clone();
            async move {
                let token = accounts.create_session(id, now, 30).await.unwrap();
                format!("xt_session={token}")
            }
        };
        let (o, m) = (session(owner.id).await, session(other.id).await);
        let app = app_with(pool.clone());
        let q = |site: &str| {
            format!(
                r#"{{"site":"{site}","from":"2026-12-01T00:00:00Z","to":"2026-12-08T00:00:00Z","metrics":["visitors"],"dimensions":[],"filters":[],"granularity":null,"sort":null,"limit":10,"offset":0}}"#
            )
        };

        let rt = "/api/insights/realtime";
        assert_eq!(
            call(&app, "GET", rt, &o, "").await.0,
            StatusCode::BAD_REQUEST
        );
        let other_site = format!("{rt}?site=b.test");
        assert_eq!(
            call(&app, "GET", &other_site, &o, "").await.0,
            StatusCode::NOT_FOUND
        );
        let own_site = format!("{rt}?site=A.test");
        assert_eq!(call(&app, "GET", &own_site, &o, "").await.0, StatusCode::OK);
        assert_eq!(
            call(&app, "GET", &own_site, &m, "").await.0,
            StatusCode::NOT_FOUND
        );

        let qp = "/api/insights/query";
        assert_eq!(
            call(&app, "POST", qp, &o, "nope").await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(&app, "POST", qp, &o, &q("b.test")).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&app, "POST", qp, &m, &q("a.test")).await.0,
            StatusCode::NOT_FOUND
        );
        let bad_events = "/api/insights/events?site=a.test&from=yesterday&to=2026-12-08T00:00:00Z";
        assert_eq!(
            call(&app, "GET", bad_events, &o, "").await.0,
            StatusCode::BAD_REQUEST
        );

        let csv = Request::builder()
            .method("POST")
            .uri("/api/insights/query.csv")
            .header("content-type", "application/json")
            .header("cookie", &o)
            .body(Body::from(q("a.test")))
            .unwrap();
        let res = app.clone().oneshot(csv).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()[CONTENT_DISPOSITION],
            "attachment; filename=\"insights.csv\""
        );

        let s = format!("/api/workspaces/{tenant}/insights");
        assert_eq!(
            call(&app, "GET", &s, &o, "").await,
            (StatusCode::OK, r#"{"ip_mode":"truncated"}"#.into())
        );
        assert_eq!(call(&app, "GET", &s, &m, "").await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            call(&app, "PUT", &s, &m, r#"{"ip_mode":"off"}"#).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&app, "PUT", &s, &o, r#"{"ip_mode":"sometimes"}"#)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        accounts
            .add_member(owner.id, tenant, "m@a.test", Role::Member, now)
            .await
            .unwrap();
        assert_eq!(
            call(&app, "PUT", &s, &m, r#"{"ip_mode":"off"}"#).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(&app, "PUT", &s, &o, r#"{"ip_mode":"off"}"#).await.0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "GET", &s, &m, "").await,
            (StatusCode::OK, r#"{"ip_mode":"off"}"#.into())
        );
    }
}
