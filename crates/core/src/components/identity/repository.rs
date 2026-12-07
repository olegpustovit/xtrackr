use chrono::{DateTime, TimeDelta, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use super::{IdentifierHasher, IdentifierKind, normalize_email, normalize_phone};

/// Anonymous events this many days before identification are attached to the customer.
pub const REHYDRATE_DAYS: i64 = 28;

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("no usable identifier or browser")]
    Empty,
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub customer_id: i64,
    /// True when no existing customer matched and one was created.
    pub created: bool,
    /// Customers merged into `customer_id` by this call (ascending).
    pub merged: Vec<i64>,
    /// Events newly attached by rehydration.
    pub rehydrated: u64,
}

#[derive(Clone)]
pub struct Identity {
    pool: PgPool,
    hasher: IdentifierHasher,
    default_cc: Option<String>,
    rehydrate: bool,
}

impl Identity {
    pub fn new(pool: PgPool, hasher: IdentifierHasher, default_cc: Option<String>) -> Self {
        Self {
            pool,
            hasher,
            default_cc,
            rehydrate: true,
        }
    }

    /// Skip rehydration: earlier anonymous events stay unattached. Used by the replay ablation.
    pub fn without_rehydration(mut self) -> Self {
        self.rehydrate = false;
        self
    }

    /// Resolve raw identifiers and browsers to one customer in the workspace.
    /// Unusable identifiers are ignored. 0 matches create, 1 reuses, many merge into the lowest id,
    /// all in one transaction. Then events of `browsers` from the 28 days before `at` that have
    /// no customer are attached (rehydration). Calling it again with the same input changes nothing.
    pub async fn identify(
        &self,
        tenant_id: i64,
        browsers: &[Uuid],
        identifiers: &[(IdentifierKind, &str)],
        at: DateTime<Utc>,
    ) -> Result<Resolution, IdentityError> {
        let mut identifiers: Vec<_> = identifiers
            .iter()
            .filter_map(|&(kind, raw)| {
                let normalized = match kind {
                    IdentifierKind::Email => normalize_email(raw),
                    IdentifierKind::Phone => normalize_phone(raw, self.default_cc.as_deref()),
                }?;
                Some((kind as i16, self.hasher.hash(kind, &normalized)))
            })
            .collect();
        if identifiers.is_empty() && browsers.is_empty() {
            return Err(IdentityError::Empty);
        }
        identifiers.sort_unstable();
        identifiers.dedup();
        let (kinds, hashes): (Vec<_>, Vec<_>) = identifiers
            .iter()
            .map(|(kind, hash)| (*kind, hash.as_slice()))
            .unzip();
        let locks: Vec<_> = identifiers
            .iter()
            .map(|(_, hash)| {
                i64::from_be_bytes([
                    hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7],
                ])
            })
            .chain(
                browsers
                    .iter()
                    .map(|browser| (browser.as_u128() >> 64) as i64),
            )
            .collect();

        let mut resolution = loop {
            let mut tx = self.pool.begin().await?;
            sqlx::query!(
                "SELECT pg_advisory_xact_lock(key)::text FROM (
                    SELECT DISTINCT hashtextextended(raw_key::text, $2) AS key
                    FROM unnest($1::bigint[]) AS raw_key
                ) scoped ORDER BY key",
                &locks,
                tenant_id,
            )
            .fetch_all(&mut *tx)
            .await?;

            let matches = sqlx::query!(
                "SELECT id, merged_into FROM customers WHERE tenant_id = $4 AND id IN (
                    SELECT i.customer_id FROM identifiers i
                    JOIN unnest($1::smallint[], $2::bytea[]) AS k(kind, hash) USING (kind, hash)
                    WHERE i.tenant_id = $4
                    UNION
                    SELECT customer_id FROM browser_customers WHERE tenant_id = $4 AND browser_id = ANY($3)
                ) ORDER BY id FOR NO KEY UPDATE",
                &kinds,
                &hashes as _,
                browsers,
                tenant_id,
            )
            .fetch_all(&mut *tx)
            .await?;
            // Different supplied keys can still lead to the same customer.
            if matches.iter().any(|row| row.merged_into.is_some()) {
                tx.rollback().await?;
                continue;
            }
            let created = matches.is_empty();
            let customer_id = match matches.first() {
                Some(row) => row.id,
                None => sqlx::query_scalar!(
                    "INSERT INTO customers (created_at, tenant_id) VALUES ($1, $2) RETURNING id",
                    at,
                    tenant_id
                )
                .fetch_one(&mut *tx)
                .await?,
            };
            let merged: Vec<_> = matches.iter().skip(1).map(|row| row.id).collect();
            if !merged.is_empty() {
                sqlx::query!(
                    "WITH moved_identifiers AS (
                        UPDATE identifiers SET customer_id = $1 WHERE tenant_id = $3 AND customer_id = ANY($2)
                    ), moved_browsers AS (
                        UPDATE browser_customers SET customer_id = $1 WHERE tenant_id = $3 AND customer_id = ANY($2)
                    ), moved_events AS (
                        UPDATE events SET customer_id = $1 FROM sites
                        WHERE events.site = sites.host AND sites.tenant_id = $3 AND customer_id = ANY($2)
                    ), moved_orders AS (
                        UPDATE orders SET customer_id = $1 FROM sites
                        WHERE orders.site = sites.host AND sites.tenant_id = $3 AND customer_id = ANY($2)
                    )
                    UPDATE customers SET merged_into = $1 WHERE tenant_id = $3 AND id = ANY($2)",
                    customer_id,
                    &merged,
                    tenant_id,
                )
                .execute(&mut *tx)
                .await?;
            }
            sqlx::query!(
                "WITH linked_identifiers AS (
                    INSERT INTO identifiers (tenant_id, kind, hash, customer_id, created_at)
                    SELECT $6, kind, hash, $1, $2 FROM unnest($3::smallint[], $4::bytea[]) AS k(kind, hash)
                    ON CONFLICT (tenant_id, kind, hash) DO UPDATE SET customer_id = EXCLUDED.customer_id
                    WHERE identifiers.customer_id <> EXCLUDED.customer_id
                )
                INSERT INTO browser_customers (tenant_id, browser_id, customer_id, created_at)
                SELECT DISTINCT $6, browser_id, $1, $2 FROM unnest($5::uuid[]) AS browser_id
                ON CONFLICT (tenant_id, browser_id) DO UPDATE SET customer_id = EXCLUDED.customer_id
                WHERE browser_customers.customer_id <> EXCLUDED.customer_id",
                customer_id, at, &kinds, &hashes as _, browsers, tenant_id,
            ).execute(&mut *tx).await?;
            tx.commit().await?;
            break Resolution {
                customer_id,
                created,
                merged,
                rehydrated: 0,
            };
        };

        if self.rehydrate && !browsers.is_empty() {
            let since = at
                .checked_sub_signed(TimeDelta::days(REHYDRATE_DAYS))
                .unwrap_or(DateTime::<Utc>::MIN_UTC);
            loop {
                // A merge between commit and rehydration can change the target.
                let attached = sqlx::query!(
                    "WITH target AS (
                        SELECT id, merged_into FROM customers WHERE id = $1 AND tenant_id = $5 FOR NO KEY UPDATE
                    ), attached_events AS (
                        UPDATE events SET customer_id = target.id FROM target, sites
                        WHERE events.site = sites.host AND sites.tenant_id = $5
                        AND target.merged_into IS NULL AND browser_id = ANY($2)
                        AND customer_id IS NULL AND ts >= $3 AND ts <= $4
                        RETURNING 1
                    ), attached_orders AS (
                        UPDATE orders SET customer_id = target.id FROM target, sites
                        WHERE orders.site = sites.host AND sites.tenant_id = $5
                        AND target.merged_into IS NULL AND browser_id = ANY($2) AND customer_id IS NULL
                    )
                    SELECT merged_into, (SELECT count(*) FROM attached_events) AS \"rehydrated!\" FROM target",
                    resolution.customer_id, browsers, since, at, tenant_id,
                ).fetch_one(&self.pool).await?;
                if let Some(target) = attached.merged_into {
                    resolution.customer_id = target;
                } else {
                    resolution.rehydrated = attached.rehydrated as u64;
                    break;
                }
            }
        }
        Ok(resolution)
    }

    /// The customer a browser resolves to, if any.
    pub async fn customer_of(
        &self,
        tenant_id: i64,
        browser: Uuid,
    ) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar!(
            "SELECT customer_id FROM browser_customers WHERE tenant_id = $1 AND browser_id = $2",
            tenant_id,
            browser
        )
        .fetch_optional(&self.pool)
        .await
    }
}
