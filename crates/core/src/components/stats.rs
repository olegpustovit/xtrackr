//! Read-side reports for the owner dashboard.
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sqlx::PgPool;

#[derive(Debug, Serialize, PartialEq)]
pub struct Totals {
    pub pageviews: i64,
    /// Distinct browser IDs (consented visitors only; cookieless hits have none).
    pub visitors: i64,
    pub sessions: i64,
    /// Canonical orders.
    pub conversions: i64,
    pub revenue_cents: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Day {
    pub day: NaiveDate,
    pub pageviews: i64,
    pub visitors: i64,
    pub sessions: i64,
    pub conversions: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Row {
    pub key: String,
    pub count: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Report {
    pub totals: Totals,
    pub days: Vec<Day>,
    pub pages: Vec<Row>,
    pub referrers: Vec<Row>,
    pub utm_sources: Vec<Row>,
    /// Non-pageview event names (custom events and goals) by count.
    pub events: Vec<Row>,
}

/// Report for one site in [from, to). Top lists are limited to `limit` rows. Days are UTC.
pub async fn report(pool: &PgPool, site: &str, from: DateTime<Utc>, to: DateTime<Utc>, limit: i64) -> Result<Report, sqlx::Error> {
    todo!("{pool:?} {site} {from} {to} {limit}")
}

/// Sites that have events, for the dashboard picker.
pub async fn sites(pool: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    todo!("{pool:?}")
}
