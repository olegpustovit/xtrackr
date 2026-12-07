use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use super::{IdentifierHasher, IdentifierKind};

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
}

impl Identity {
    pub fn new(pool: PgPool, hasher: IdentifierHasher, default_cc: Option<String>) -> Self {
        Self { pool, hasher, default_cc }
    }

    /// Resolve raw identifiers (and optionally the browser that supplied them) to one customer.
    /// Unusable identifiers are ignored. 0 matches create, 1 reuses, many merge into the lowest id,
    /// all in one transaction. Then events of `browsers` from the 28 days before `at` that have
    /// no customer are attached (rehydration). Calling it again with the same input changes nothing.
    pub async fn identify(
        &self,
        browsers: &[Uuid],
        identifiers: &[(IdentifierKind, &str)],
        at: DateTime<Utc>,
    ) -> Result<Resolution, IdentityError> {
        todo!("{browsers:?} {identifiers:?} {at} {:?} {:?}", self.pool, self.default_cc.as_deref().map(|_| self.hasher.hash(IdentifierKind::Email, "")))
    }

    /// The customer a browser resolves to, if any.
    pub async fn customer_of(&self, browser: Uuid) -> Result<Option<i64>, sqlx::Error> {
        todo!("{browser}")
    }
}
