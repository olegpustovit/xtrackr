use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};

use sqlx::PgPool;
use tokio::sync::Mutex;

/// In-memory map of site host -> tenant id for the ingest path. Read-mostly:
/// readers take a short read lock (never across .await); `reload` swaps the whole map.
#[derive(Default)]
pub struct SiteDirectory {
    map: RwLock<HashMap<Box<str>, i64>>,
    reload_lock: Mutex<()>,
}

impl SiteDirectory {
    /// Load all sites.
    pub async fn load(pool: &PgPool) -> Result<Self, sqlx::Error> {
        Ok(Self {
            map: RwLock::new(read_sites(pool).await?),
            reload_lock: Mutex::new(()),
        })
    }
    /// Re-read all sites (call after adding or removing one).
    pub async fn reload(&self, pool: &PgPool) -> Result<(), sqlx::Error> {
        // Keep a slower reload from overwriting a newer snapshot.
        let _reload = self.reload_lock.lock().await;
        let map = read_sites(pool).await?;
        let old = std::mem::replace(
            &mut *self.map.write().unwrap_or_else(PoisonError::into_inner),
            map,
        );
        drop(old);
        Ok(())
    }
    /// Tenant that owns `host` (exact, lower-case match).
    pub fn tenant_of(&self, host: &str) -> Option<i64> {
        self.map
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(host)
            .copied()
    }
}

async fn read_sites(pool: &PgPool) -> Result<HashMap<Box<str>, i64>, sqlx::Error> {
    Ok(sqlx::query!("SELECT host, tenant_id FROM sites")
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| (row.host.into_boxed_str(), row.tenant_id))
        .collect())
}
