//! GET /api/report for a site of one of the signed-in user's workspaces.
use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::header::CACHE_CONTROL;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use xtrackr_core::components::stats;

use super::auth::SignedIn;
use super::{ApiError, AppState};

/// Rows per top list in a report.
const TOP_ROWS: i64 = 20;
/// Longest report range in days.
const MAX_DAYS: i64 = 400;

#[derive(Deserialize)]
pub struct ReportQuery {
    site: String,
    from: NaiveDate,
    to: NaiveDate,
}

pub async fn report(
    State(app): State<AppState>,
    SignedIn(user): SignedIn,
    query: Result<Query<ReportQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(q) =
        query.map_err(|_| ApiError::BadRequest("expected site, from and to (YYYY-MM-DD)"))?;
    let (from, to) = range(q.from, q.to)?;
    let site = q.site.trim().to_ascii_lowercase();
    // Only sites of the user's workspaces; anything else looks like it does not exist.
    app.accounts
        .site_tenant_for_user(user.id, &site)
        .await?
        .ok_or(ApiError::NotFound)?;
    let report = stats::report(&app.pool, &site, from, to, TOP_ROWS)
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
