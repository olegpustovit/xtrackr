//! Data retention: delete events and orders older than the configured number of days.
use chrono::{DateTime, Duration, Utc};
use sqlx::PgPool;

/// Delete rows older than `now - days`. Returns rows deleted (events + orders).
pub async fn purge(pool: &PgPool, days: u32, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    let cutoff = now - Duration::days(days.into());
    let mut tx = pool.begin().await?;
    let events = sqlx::query!("DELETE FROM events WHERE ts < $1", cutoff)
        .execute(&mut *tx)
        .await?;
    let orders = sqlx::query!("DELETE FROM orders WHERE first_seen < $1", cutoff)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(events.rows_affected() + orders.rows_affected())
}
