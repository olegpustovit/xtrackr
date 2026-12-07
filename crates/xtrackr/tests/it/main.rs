#[path = "../../src/bench/orders.rs"]
#[allow(dead_code)]
mod orders;

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn all_order_scenarios(pool: sqlx::PgPool) {
    let outcomes = orders::scenarios(&pool).await.unwrap();
    assert_eq!(outcomes.len(), 58);
    for outcome in outcomes {
        assert!(outcome.passed(), "{outcome:?}");
    }
}
