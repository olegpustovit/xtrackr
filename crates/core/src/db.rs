use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Connect with a small pool and apply the embedded forward-only migrations.
pub async fn connect(url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(max_connections)
        .connect(url)
        .await?;
    // Optional modules (insights) keep their own migrations in the same table; tolerate them.
    let mut migrator = sqlx::migrate::Migrator { ..MIGRATOR.clone() };
    migrator.set_ignore_missing(true);
    migrator.run(&pool).await?;
    Ok(pool)
}
