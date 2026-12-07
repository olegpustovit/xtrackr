use chrono::{DateTime, Utc};
use sqlx::{Encode, PgPool, Postgres, Type, postgres::PgHasArrayType};
use uuid::Uuid;

use super::Event;

/// Insert a batch with one multi-row statement (UNNEST of column arrays).
/// Duplicate client_id rows are skipped (ON CONFLICT DO NOTHING).
/// customer_id is filled from browser_customers when the browser is already resolved.
/// Returns the number of rows inserted.
pub async fn insert_batch(pool: &PgPool, events: &[Event]) -> Result<u64, sqlx::Error> {
    let batch = Batch {
        client_id: events.iter().map(|event| event.client_id).collect(),
        site: events.iter().map(|event| event.site.as_str()).collect(),
        browser_id: events.iter().map(|event| event.browser_id).collect(),
        session_id: events.iter().map(|event| event.session_id).collect(),
        ts: events.iter().map(|event| event.ts).collect(),
        name: events.iter().map(|event| event.name.as_str()).collect(),
        path: events.iter().map(|event| event.path.as_str()).collect(),
        referrer: events
            .iter()
            .map(|event| event.referrer.as_deref())
            .collect(),
        utm_source: events
            .iter()
            .map(|event| event.utm_source.as_deref())
            .collect(),
        utm_medium: events
            .iter()
            .map(|event| event.utm_medium.as_deref())
            .collect(),
        utm_campaign: events
            .iter()
            .map(|event| event.utm_campaign.as_deref())
            .collect(),
        browser_family: events
            .iter()
            .map(|event| event.browser_family.code())
            .collect(),
        order_id: events
            .iter()
            .map(|event| event.order_id.as_deref())
            .collect(),
        value_cents: events.iter().map(|event| event.value_cents).collect(),
        currency: events
            .iter()
            .map(|event| event.currency.as_deref())
            .collect(),
    };
    batch.insert(pool).await
}

pub(super) struct Batch<T> {
    client_id: Vec<Uuid>,
    site: Vec<T>,
    browser_id: Vec<Option<Uuid>>,
    session_id: Vec<Option<Uuid>>,
    ts: Vec<DateTime<Utc>>,
    name: Vec<T>,
    path: Vec<T>,
    referrer: Vec<Option<T>>,
    utm_source: Vec<Option<T>>,
    utm_medium: Vec<Option<T>>,
    utm_campaign: Vec<Option<T>>,
    browser_family: Vec<i16>,
    order_id: Vec<Option<T>>,
    value_cents: Vec<Option<i64>>,
    currency: Vec<Option<T>>,
}

impl Batch<String> {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            client_id: Vec::with_capacity(capacity),
            site: Vec::with_capacity(capacity),
            browser_id: Vec::with_capacity(capacity),
            session_id: Vec::with_capacity(capacity),
            ts: Vec::with_capacity(capacity),
            name: Vec::with_capacity(capacity),
            path: Vec::with_capacity(capacity),
            referrer: Vec::with_capacity(capacity),
            utm_source: Vec::with_capacity(capacity),
            utm_medium: Vec::with_capacity(capacity),
            utm_campaign: Vec::with_capacity(capacity),
            browser_family: Vec::with_capacity(capacity),
            order_id: Vec::with_capacity(capacity),
            value_cents: Vec::with_capacity(capacity),
            currency: Vec::with_capacity(capacity),
        }
    }

    pub(super) fn push(&mut self, event: Event) {
        self.client_id.push(event.client_id);
        self.site.push(event.site);
        self.browser_id.push(event.browser_id);
        self.session_id.push(event.session_id);
        self.ts.push(event.ts);
        self.name.push(event.name);
        self.path.push(event.path);
        self.referrer.push(event.referrer);
        self.utm_source.push(event.utm_source);
        self.utm_medium.push(event.utm_medium);
        self.utm_campaign.push(event.utm_campaign);
        self.browser_family.push(event.browser_family.code());
        self.order_id.push(event.order_id);
        self.value_cents.push(event.value_cents);
        self.currency.push(event.currency);
    }

    pub(super) fn clear(&mut self) {
        self.client_id.clear();
        self.site.clear();
        self.browser_id.clear();
        self.session_id.clear();
        self.ts.clear();
        self.name.clear();
        self.path.clear();
        self.referrer.clear();
        self.utm_source.clear();
        self.utm_medium.clear();
        self.utm_campaign.clear();
        self.browser_family.clear();
        self.order_id.clear();
        self.value_cents.clear();
        self.currency.clear();
    }
}

impl<T> Batch<T>
where
    T: for<'q> Encode<'q, Postgres> + Type<Postgres> + PgHasArrayType + Sync,
{
    pub(super) fn len(&self) -> usize {
        self.client_id.len()
    }

    pub(super) async fn insert(&self, pool: &PgPool) -> Result<u64, sqlx::Error> {
        if self.len() == 0 {
            return Ok(0);
        }
        let result = sqlx::query!(
            "INSERT INTO events (
                client_id, site, browser_id, session_id, customer_id, ts, name, path,
                referrer, utm_source, utm_medium, utm_campaign, browser_family, order_id, value_cents, currency
             )
             SELECT batch.client_id, batch.site, batch.browser_id, batch.session_id, bc.customer_id,
                    batch.ts, batch.name, batch.path, batch.referrer, batch.utm_source,
                    batch.utm_medium, batch.utm_campaign, batch.browser_family, batch.order_id, batch.value_cents,
                    batch.currency
             FROM UNNEST(
                 $1::uuid[], $2::text[], $3::uuid[], $4::uuid[], $5::timestamptz[], $6::text[], $7::text[],
                 $8::text[], $9::text[], $10::text[], $11::text[], $12::int2[], $13::text[], $14::int8[],
                 $15::text[]
             ) AS batch (client_id, site, browser_id, session_id, ts, name, path, referrer,
                         utm_source, utm_medium, utm_campaign, browser_family, order_id, value_cents, currency)
             LEFT JOIN sites s ON s.host = batch.site
             LEFT JOIN browser_customers bc ON bc.tenant_id = s.tenant_id AND bc.browser_id = batch.browser_id
             ON CONFLICT (client_id) DO NOTHING",
            self.client_id.as_slice() as _,
            self.site.as_slice() as _,
            self.browser_id.as_slice() as _,
            self.session_id.as_slice() as _,
            self.ts.as_slice() as _,
            self.name.as_slice() as _,
            self.path.as_slice() as _,
            self.referrer.as_slice() as _,
            self.utm_source.as_slice() as _,
            self.utm_medium.as_slice() as _,
            self.utm_campaign.as_slice() as _,
            self.browser_family.as_slice() as _,
            self.order_id.as_slice() as _,
            self.value_cents.as_slice() as _,
            self.currency.as_slice() as _,
        ).execute(pool).await?;
        Ok(result.rows_affected())
    }
}
