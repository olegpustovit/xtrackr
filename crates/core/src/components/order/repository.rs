use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderSource {
    Pixel,
    Webhook,
}

impl OrderSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Webhook => "webhook",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderReport {
    pub site: String,
    pub order_id: String,
    pub source: OrderSource,
    pub at: DateTime<Utc>,
    pub browser_id: Option<Uuid>,
    pub customer_id: Option<i64>,
    pub value_cents: Option<i64>,
    pub currency: Option<String>,
    pub path: Option<String>,
    pub referrer: Option<String>,
    pub utm_source: Option<String>,
    pub utm_medium: Option<String>,
    pub utm_campaign: Option<String>,
}

/// One atomic single-row upsert (INSERT ... ON CONFLICT DO UPDATE).
/// sources: array union without duplicates. reports: +1.
/// Attribution context (browser_id, path, referrer, utm_*): the pixel's value wins; a webhook
/// only fills what is still NULL. Order fields (value_cents, currency, customer_id): the webhook's
/// non-NULL value wins; a pixel only fills what is still NULL. first_seen = least, updated_at = greatest.
/// Any delivery order and any number of retries end in the same row (except reports and updated_at).
pub async fn record(pool: &PgPool, report: &OrderReport) -> Result<(), sqlx::Error> {
    todo!("{pool:?} {report:?}")
}
