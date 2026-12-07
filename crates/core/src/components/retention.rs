//! Data retention: delete events and orders older than the configured number of days.
use chrono::{DateTime, Duration, Utc};
use sqlx::PgPool;

/// Delete rows older than `now - days`. Returns rows deleted (events + orders).
pub async fn purge(pool: &PgPool, days: u32, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    todo!("{pool:?} {:?}", now - Duration::days(days.into()))
}
