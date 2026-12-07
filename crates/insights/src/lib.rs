//! Optional analytics module ("insights") layered on top of xtrackr's core tables.
//! The core crate never depends on this crate; the server compiles it only with the `insights` feature.
//! It adds request context per event (IP, geo, OS, device, browser, screen, language), a query engine
//! over core `events` joined with `event_context`, funnels, realtime and a raw event grid.

pub mod capture;
pub mod geo;
pub mod query;
pub mod settings;
pub mod ua;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Apply insights migrations (after core migrations).
pub async fn migrate(pool: &sqlx::PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    let mut m = sqlx::migrate::Migrator { ..MIGRATOR.clone() };
    m.set_ignore_missing(true);
    m.run(pool).await
}
