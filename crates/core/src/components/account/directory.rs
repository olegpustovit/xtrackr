use std::collections::HashMap;
use std::sync::RwLock;

use sqlx::PgPool;

/// In-memory map of site host -> tenant id for the ingest path. Read-mostly:
/// readers take a short read lock (never across .await); `reload` swaps the whole map.
#[derive(Default)]
pub struct SiteDirectory {
    map: RwLock<HashMap<Box<str>, i64>>,
}

impl SiteDirectory {
    /// Load all sites.
    pub async fn load(pool: &PgPool) -> Result<Self, sqlx::Error> {
        todo!("{pool:?}")
    }
    /// Re-read all sites (call after adding or removing one).
    pub async fn reload(&self, pool: &PgPool) -> Result<(), sqlx::Error> {
        todo!("{pool:?} {:?}", self.map.read().map(|m| m.len()))
    }
    /// Tenant that owns `host` (exact, lower-case match).
    pub fn tenant_of(&self, host: &str) -> Option<i64> {
        todo!("{host}")
    }
}
