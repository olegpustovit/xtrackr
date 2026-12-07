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
    sqlx::query!(
        "INSERT INTO orders (
            site, order_id, sources, reports, browser_id, customer_id, value_cents, currency,
            path, referrer, utm_source, utm_medium, utm_campaign, first_seen, updated_at
         ) VALUES ($1, $2, ARRAY[$3::text], 1, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $13)
         ON CONFLICT (site, order_id) DO UPDATE SET
            sources = ARRAY(SELECT DISTINCT unnest(orders.sources || EXCLUDED.sources) ORDER BY 1),
            reports = orders.reports + 1,
            browser_id = CASE WHEN $3 = 'pixel'
                THEN COALESCE(EXCLUDED.browser_id, orders.browser_id)
                ELSE COALESCE(orders.browser_id, EXCLUDED.browser_id) END,
            customer_id = CASE WHEN $3 = 'webhook'
                THEN COALESCE(EXCLUDED.customer_id, orders.customer_id)
                ELSE COALESCE(orders.customer_id, EXCLUDED.customer_id) END,
            value_cents = CASE WHEN $3 = 'webhook'
                THEN COALESCE(EXCLUDED.value_cents, orders.value_cents)
                ELSE COALESCE(orders.value_cents, EXCLUDED.value_cents) END,
            currency = CASE WHEN $3 = 'webhook'
                THEN COALESCE(EXCLUDED.currency, orders.currency)
                ELSE COALESCE(orders.currency, EXCLUDED.currency) END,
            path = CASE WHEN $3 = 'pixel'
                THEN COALESCE(EXCLUDED.path, orders.path)
                ELSE COALESCE(orders.path, EXCLUDED.path) END,
            referrer = CASE WHEN $3 = 'pixel'
                THEN COALESCE(EXCLUDED.referrer, orders.referrer)
                ELSE COALESCE(orders.referrer, EXCLUDED.referrer) END,
            utm_source = CASE WHEN $3 = 'pixel'
                THEN COALESCE(EXCLUDED.utm_source, orders.utm_source)
                ELSE COALESCE(orders.utm_source, EXCLUDED.utm_source) END,
            utm_medium = CASE WHEN $3 = 'pixel'
                THEN COALESCE(EXCLUDED.utm_medium, orders.utm_medium)
                ELSE COALESCE(orders.utm_medium, EXCLUDED.utm_medium) END,
            utm_campaign = CASE WHEN $3 = 'pixel'
                THEN COALESCE(EXCLUDED.utm_campaign, orders.utm_campaign)
                ELSE COALESCE(orders.utm_campaign, EXCLUDED.utm_campaign) END,
            first_seen = LEAST(orders.first_seen, EXCLUDED.first_seen),
            updated_at = GREATEST(orders.updated_at, EXCLUDED.updated_at)",
        report.site,
        report.order_id,
        report.source.as_str(),
        report.browser_id,
        report.customer_id,
        report.value_cents,
        report.currency,
        report.path,
        report.referrer,
        report.utm_source,
        report.utm_medium,
        report.utm_campaign,
        report.at,
    )
    .execute(pool)
    .await?;
    Ok(())
}
