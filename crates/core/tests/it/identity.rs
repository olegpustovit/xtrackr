use chrono::{DateTime, TimeDelta, Utc};
use sqlx::PgPool;
use uuid::Uuid;
use xtrackr_core::components::identity::{
    IdentifierHasher, IdentifierKind::Email, Identity, IdentityError, Resolution,
};

fn identity(pool: &PgPool) -> Identity {
    Identity::new(
        pool.clone(),
        IdentifierHasher::new(b"test-key"),
        Some("1".into()),
    )
}

async fn event(pool: &PgPool, browser: Uuid, at: DateTime<Utc>, customer: Option<i64>) -> i64 {
    sqlx::query_scalar!(
        "INSERT INTO events (client_id, site, browser_id, ts, customer_id, name, path, browser_family)
         VALUES ($1, 'example.com', $2, $3, $4, 'pageview', '/', 0) RETURNING id",
        Uuid::new_v4(), browser, at, customer,
    ).fetch_one(pool).await.unwrap()
}

async fn order(
    pool: &PgPool,
    order: &str,
    browser: Uuid,
    at: DateTime<Utc>,
    customer: Option<i64>,
) {
    sqlx::query!(
        "INSERT INTO orders (site, order_id, sources, reports, browser_id, first_seen, updated_at, customer_id)
         VALUES ('example.com', $1, ARRAY['pixel'], 1, $2, $3, $3, $4)",
        order, browser, at, customer,
    ).execute(pool).await.unwrap();
}

async fn event_customer(pool: &PgPool, id: i64) -> Option<i64> {
    sqlx::query_scalar!("SELECT customer_id FROM events WHERE id = $1", id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn order_customer(pool: &PgPool, id: &str) -> Option<i64> {
    sqlx::query_scalar!(
        "SELECT customer_id FROM orders WHERE site = 'example.com' AND order_id = $1",
        id
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn rejects_empty(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    assert!(matches!(
        identity(&pool)
            .identify(tenant, &[], &[(Email, "invalid")], Utc::now())
            .await,
        Err(IdentityError::Empty)
    ));
}

#[sqlx::test]
async fn creates_and_reuses_by_normalized_identifier(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool);
    let at = Utc::now();
    let browser = Uuid::new_v4();
    assert_eq!(identity.customer_of(tenant, browser).await.unwrap(), None);
    let created = identity
        .identify(
            tenant,
            &[],
            &[
                (Email, " Ada+test@Example.com "),
                (Email, "ada@example.com"),
                (Email, "invalid"),
            ],
            at,
        )
        .await
        .unwrap();
    assert!(created.created);
    assert!(created.merged.is_empty());
    assert_eq!(
        sqlx::query_scalar!("SELECT count(*) FROM identifiers")
            .fetch_one(&pool)
            .await
            .unwrap(),
        Some(1)
    );
    let reused = identity
        .identify(tenant, &[browser], &[(Email, "ada@example.com")], at)
        .await
        .unwrap();
    assert_eq!(
        reused,
        Resolution {
            created: false,
            ..created
        }
    );
    assert_eq!(
        identity.customer_of(tenant, browser).await.unwrap(),
        Some(reused.customer_id)
    );
}

#[sqlx::test]
async fn merges_many_into_lowest(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool);
    let at = Utc::now();
    let browsers = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    let mut ids = Vec::new();
    for (browser, email) in
        browsers
            .into_iter()
            .zip(["a@example.com", "b@example.com", "c@example.com"])
    {
        ids.push(
            identity
                .identify(tenant, &[browser], &[(Email, email)], at)
                .await
                .unwrap()
                .customer_id,
        );
    }
    let event = event(&pool, browsers[1], at - TimeDelta::days(40), Some(ids[1])).await;
    order(&pool, "order", browsers[2], at, Some(ids[2])).await;
    let merged = identity
        .identify(tenant, &[browsers[2], browsers[1], browsers[0]], &[], at)
        .await
        .unwrap();
    assert_eq!(
        merged,
        Resolution {
            customer_id: ids[0],
            created: false,
            merged: ids[1..].to_vec(),
            rehydrated: 0
        }
    );
    let retry = identity
        .identify(tenant, &[browsers[2], browsers[1], browsers[0]], &[], at)
        .await
        .unwrap();
    assert_eq!(
        retry,
        Resolution {
            customer_id: ids[0],
            created: false,
            merged: vec![],
            rehydrated: 0
        }
    );
    assert_eq!(event_customer(&pool, event).await, Some(ids[0]));
    assert_eq!(order_customer(&pool, "order").await, Some(ids[0]));
    for browser in browsers {
        assert_eq!(
            identity.customer_of(tenant, browser).await.unwrap(),
            Some(ids[0])
        );
    }
    for email in ["b@example.com", "c@example.com"] {
        let resolved = identity
            .identify(tenant, &[], &[(Email, email)], at)
            .await
            .unwrap();
        assert_eq!(resolved.customer_id, ids[0]);
        assert!(!resolved.created);
    }
    assert_eq!(
        sqlx::query_scalar!(
            "SELECT id FROM customers WHERE merged_into = $1 ORDER BY id",
            ids[0]
        )
        .fetch_all(&pool)
        .await
        .unwrap(),
        ids[1..]
    );
}

#[sqlx::test]
async fn links_two_browsers_without_identifiers(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool);
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let resolved = identity
        .identify(tenant, &[a, b, a], &[], Utc::now())
        .await
        .unwrap();
    assert!(resolved.created);
    assert!(resolved.merged.is_empty());
    assert_eq!(
        identity.customer_of(tenant, a).await.unwrap(),
        Some(resolved.customer_id)
    );
    assert_eq!(
        identity.customer_of(tenant, b).await.unwrap(),
        Some(resolved.customer_id)
    );
}

#[sqlx::test]
async fn rehydrates_window_and_converges_on_retry(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool);
    let at = Utc::now();
    let browser = Uuid::new_v4();
    let other = Uuid::new_v4();
    let recent = event(&pool, browser, at - TimeDelta::days(27), None).await;
    let lower = event(&pool, browser, at - TimeDelta::days(28), None).await;
    let upper = event(&pool, browser, at, None).await;
    let outside = event(&pool, browser, at - TimeDelta::days(29), None).await;
    let future = event(&pool, browser, at + TimeDelta::seconds(1), None).await;
    let unrelated = event(&pool, other, at, None).await;
    order(&pool, "matching", browser, at, None).await;
    order(&pool, "unrelated", other, at, None).await;
    let identifiers = [(Email, "ada@example.com")];
    let first = identity
        .identify(tenant, &[browser], &identifiers, at)
        .await
        .unwrap();
    assert!(first.created);
    assert_eq!(first.rehydrated, 3);
    for id in [recent, lower, upper] {
        assert_eq!(event_customer(&pool, id).await, Some(first.customer_id));
    }
    for id in [outside, future, unrelated] {
        assert_eq!(event_customer(&pool, id).await, None);
    }
    assert_eq!(
        order_customer(&pool, "matching").await,
        Some(first.customer_id)
    );
    assert_eq!(order_customer(&pool, "unrelated").await, None);
    let second = identity
        .identify(tenant, &[browser], &identifiers, at)
        .await
        .unwrap();
    assert_eq!(
        second,
        Resolution {
            customer_id: first.customer_id,
            created: false,
            merged: vec![],
            rehydrated: 0
        }
    );
}

#[sqlx::test]
async fn without_rehydration_links_the_browser_but_not_earlier_rows(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool).without_rehydration();
    let at = Utc::now();
    let browser = Uuid::new_v4();
    let earlier = event(&pool, browser, at - TimeDelta::days(1), None).await;
    order(&pool, "earlier", browser, at, None).await;
    let resolved = identity
        .identify(tenant, &[browser], &[(Email, "ada@example.com")], at)
        .await
        .unwrap();
    assert_eq!(resolved.rehydrated, 0);
    assert_eq!(event_customer(&pool, earlier).await, None);
    assert_eq!(order_customer(&pool, "earlier").await, None);
    assert_eq!(
        identity.customer_of(tenant, browser).await.unwrap(),
        Some(resolved.customer_id)
    );
}

#[sqlx::test]
async fn concurrent_overlapping_keys_converge(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool);
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let at = Utc::now();
    let email = [(Email, "ada@example.com")];
    let left = [a, b];
    let right = [b, a];
    let (left, right) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(
            identity.identify(tenant, &left, &email, at),
            identity.identify(tenant, &right, &email, at)
        )
    })
    .await
    .unwrap();
    let (left, right) = (left.unwrap(), right.unwrap());
    assert_eq!(left.customer_id, right.customer_id);
    assert_ne!(left.created, right.created);
    assert_eq!(
        sqlx::query_scalar!("SELECT count(*) FROM customers")
            .fetch_one(&pool)
            .await
            .unwrap(),
        Some(1)
    );
}

#[sqlx::test]
async fn concurrent_merges_through_different_keys_converge(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let identity = identity(&pool);
    let at = Utc::now();
    let [a, b, c] = std::array::from_fn(|_| Uuid::new_v4());
    let emails = ["a@example.com", "b@example.com", "c@example.com"];
    let mut ids = Vec::new();
    for (browser, email) in [a, b, c].into_iter().zip(emails) {
        ids.push(
            identity
                .identify(tenant, &[browser], &[(Email, email)], at)
                .await
                .unwrap()
                .customer_id,
        );
    }

    let browsers = [a, b];
    let identifiers = [(Email, emails[1]), (Email, emails[2])];
    let (left, right) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(
            identity.identify(tenant, &browsers, &[], at),
            identity.identify(tenant, &[], &identifiers, at)
        )
    })
    .await
    .unwrap();
    assert_eq!(left.unwrap().merged.len() + right.unwrap().merged.len(), 2);
    for browser in [a, b, c] {
        assert_eq!(
            identity.customer_of(tenant, browser).await.unwrap(),
            Some(ids[0])
        );
    }
    assert_eq!(
        sqlx::query_scalar!("SELECT count(*) FROM customers WHERE merged_into IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap(),
        Some(1)
    );
}

#[sqlx::test]
async fn identity_and_rehydration_are_workspace_scoped(pool: PgPool) {
    let tenant = super::event::workspace(&pool, &["example.com"]).await;
    let other = super::event::workspace(&pool, &["other.example.com"]).await;
    let identity = identity(&pool);
    let at = Utc::now();
    let browser = Uuid::new_v4();
    let local_event = event(&pool, browser, at, None).await;
    let foreign_event = event(&pool, browser, at, None).await;
    order(&pool, "local", browser, at, None).await;
    order(&pool, "foreign", browser, at, None).await;
    sqlx::query!(
        "UPDATE events SET site = 'other.example.com' WHERE id = $1",
        foreign_event
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!("UPDATE orders SET site = 'other.example.com' WHERE order_id = 'foreign'")
        .execute(&pool)
        .await
        .unwrap();

    let email = [(Email, "ada@example.com")];
    let local = identity
        .identify(tenant, &[browser], &email, at)
        .await
        .unwrap();
    assert!(local.created);
    assert_eq!(local.rehydrated, 1);
    assert_eq!(
        event_customer(&pool, local_event).await,
        Some(local.customer_id)
    );
    assert_eq!(event_customer(&pool, foreign_event).await, None);
    assert_eq!(
        order_customer(&pool, "local").await,
        Some(local.customer_id)
    );
    assert_eq!(identity.customer_of(other, browser).await.unwrap(), None);
    assert_eq!(
        sqlx::query_scalar!("SELECT customer_id FROM orders WHERE order_id = 'foreign'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        None
    );

    let foreign = identity
        .identify(other, &[browser], &email, at)
        .await
        .unwrap();
    assert!(foreign.created);
    assert_eq!(foreign.rehydrated, 1);
    assert_ne!(local.customer_id, foreign.customer_id);
    assert_eq!(
        event_customer(&pool, local_event).await,
        Some(local.customer_id)
    );
    assert_eq!(
        event_customer(&pool, foreign_event).await,
        Some(foreign.customer_id)
    );
    assert_eq!(
        identity.customer_of(tenant, browser).await.unwrap(),
        Some(local.customer_id)
    );
    assert_eq!(
        identity.customer_of(other, browser).await.unwrap(),
        Some(foreign.customer_id)
    );
    assert_eq!(
        sqlx::query_scalar!("SELECT customer_id FROM orders WHERE order_id = 'foreign'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        Some(foreign.customer_id)
    );
}
