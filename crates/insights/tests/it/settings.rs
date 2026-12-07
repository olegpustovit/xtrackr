use sqlx::PgPool;
use xtrackr_insights::settings::{self, IpMode, truncate};

#[test]
fn truncates_ip_prefixes() {
    for (input, expected) in [
        ("192.0.2.231", "192.0.2.0"),
        ("2001:db8:abcd:9876::123", "2001:db8:abcd::"),
        ("::ffff:192.0.2.231", "192.0.2.0"),
    ] {
        let address = input.parse().unwrap();
        assert_eq!(truncate(address, IpMode::Off), None);
        assert_eq!(truncate(address, IpMode::Full), Some(address));
        assert_eq!(
            truncate(address, IpMode::Truncated),
            Some(expected.parse().unwrap())
        );
    }
}

#[sqlx::test(migrations = false)]
async fn workspace_ip_settings(pool: PgPool) {
    super::migrate(&pool).await;
    sqlx::query(
        "INSERT INTO tenants (id, name, created_at) VALUES (1, 'one', now()), (2, 'two', now())",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(settings::get(&pool, 1).await.unwrap(), IpMode::Truncated);
    for mode in [IpMode::Off, IpMode::Truncated, IpMode::Full] {
        settings::set(&pool, 1, mode).await.unwrap();
        assert_eq!(settings::get(&pool, 1).await.unwrap(), mode);
        assert_eq!(settings::get(&pool, 2).await.unwrap(), IpMode::Truncated);
    }
}
