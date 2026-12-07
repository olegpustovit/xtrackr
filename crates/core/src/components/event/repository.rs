use sqlx::PgPool;

use super::Event;

/// Insert a batch with one multi-row statement (UNNEST of column arrays).
/// Duplicate client_id rows are skipped (ON CONFLICT DO NOTHING).
/// customer_id is filled from browser_customers when the browser is already resolved.
/// Returns the number of rows inserted.
pub async fn insert_batch(pool: &PgPool, events: &[Event]) -> Result<u64, sqlx::Error> {
    todo!("{pool:?} {}", events.len())
}
