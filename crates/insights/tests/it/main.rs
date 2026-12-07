mod capture;
mod settings;
// The query tests will add their module here.

async fn migrate(pool: &sqlx::PgPool) {
    sqlx::migrate!("../core/migrations")
        .run(pool)
        .await
        .unwrap();
    xtrackr_insights::migrate(pool).await.unwrap();
}
