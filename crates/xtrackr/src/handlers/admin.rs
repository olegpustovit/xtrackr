//! Owner dashboard API: login, logout, sites, report.
use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::header::{CACHE_CONTROL, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use xtrackr_core::components::stats;

use super::auth::ADMIN_LOGOUT;
use super::{ApiError, AppState, Text, parse};

/// Rows per top list in a report.
const TOP_ROWS: i64 = 20;
/// Longest report range in days.
const MAX_DAYS: i64 = 400;

#[derive(Deserialize)]
struct Login<'a> {
    #[serde(borrow)]
    token: Text<'a>,
}

pub async fn login(State(app): State<AppState>, body: Bytes) -> Result<Response, ApiError> {
    let b: Login = parse(&body)?;
    let cookie = app.keys.login(&b.token).ok_or(ApiError::Unauthorized)?;
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]).into_response())
}

pub async fn logout() -> Response {
    (
        StatusCode::NO_CONTENT,
        [(SET_COOKIE, HeaderValue::from_static(ADMIN_LOGOUT))],
    )
        .into_response()
}

fn require_admin(app: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    if app.keys.is_admin(headers) {
        Ok(())
    } else {
        Err(ApiError::Unauthorized)
    }
}

pub async fn sites(State(app): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;
    let sites = stats::sites(&app.pool)
        .await
        .map_err(|e| ApiError::internal("list sites", e))?;
    Ok(([(CACHE_CONTROL, "no-store")], Json(sites)).into_response())
}

#[derive(Deserialize)]
pub struct ReportQuery {
    site: String,
    from: NaiveDate,
    to: NaiveDate,
}

pub async fn report(
    State(app): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ReportQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;
    let Query(q) =
        query.map_err(|_| ApiError::BadRequest("expected site, from and to (YYYY-MM-DD)"))?;
    let (from, to) = range(q.from, q.to)?;
    let report = stats::report(&app.pool, &q.site, from, to, TOP_ROWS)
        .await
        .map_err(|e| ApiError::internal("build report", e))?;
    Ok(([(CACHE_CONTROL, "no-store")], Json(report)).into_response())
}

/// UTC midnights of [from, to); `to` must be after `from` and at most MAX_DAYS later.
fn range(from: NaiveDate, to: NaiveDate) -> Result<(DateTime<Utc>, DateTime<Utc>), ApiError> {
    if !(1..=MAX_DAYS).contains(&(to - from).num_days()) {
        return Err(ApiError::BadRequest("invalid date range"));
    }
    let midnight = |d: NaiveDate| {
        d.and_hms_opt(0, 0, 0)
            .map(|t| t.and_utc())
            .ok_or(ApiError::BadRequest("invalid date"))
    };
    Ok((midnight(from)?, midnight(to)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn date_range_rules() {
        let (from, to) = range(d("2026-12-01"), d("2026-12-08")).unwrap();
        assert_eq!(
            (from.to_rfc3339().as_str(), to.to_rfc3339().as_str()),
            ("2026-12-01T00:00:00+00:00", "2026-12-08T00:00:00+00:00")
        );
        assert!(range(d("2026-12-01"), d("2026-12-01")).is_err());
        assert!(range(d("2026-12-08"), d("2026-12-01")).is_err());
        assert!(range(d("2024-01-01"), d("2026-01-01")).is_err());
    }
}
