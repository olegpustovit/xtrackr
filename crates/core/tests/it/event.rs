use chrono::Utc;
use sqlx::PgPool;
use std::time::Duration;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use uuid::Uuid;
use xtrackr_core::components::event::{
    BrowserFamily, Event, Ingest, IngestConfig, IngestError, insert_batch,
};

pub(super) fn event() -> Event {
    Event {
        client_id: Uuid::new_v4(),
        site: "example.com".into(),
        browser_id: None,
        session_id: None,
        ts: Utc::now(),
        name: "pageview".into(),
        path: "/".into(),
        referrer: None,
        utm_source: None,
        utm_medium: None,
        utm_campaign: None,
        browser_family: BrowserFamily::Safari,
        order_id: None,
        value_cents: None,
        currency: None,
    }
}

pub(super) async fn workspace(pool: &PgPool, sites: &[&str]) -> i64 {
    sqlx::query_scalar!(
        r#"WITH tenant AS (INSERT INTO tenants (name, created_at) VALUES ('Test', now()) RETURNING id),
              registered AS (
                  INSERT INTO sites (host, tenant_id, created_at)
                  SELECT host, id, now() FROM tenant CROSS JOIN unnest($1::text[]) AS host
              )
         SELECT id AS "id!" FROM tenant"#,
        sites as _,
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn batch_deduplicates_and_resolves_customers(pool: PgPool) {
    let tenant = workspace(&pool, &["example.com"]).await;
    workspace(&pool, &["other.example.com"]).await;
    let customer = sqlx::query_scalar!(
        "INSERT INTO customers (tenant_id, created_at) VALUES ($1, now()) RETURNING id",
        tenant
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let browser = Uuid::new_v4();
    sqlx::query!("INSERT INTO browser_customers (tenant_id, browser_id, customer_id, created_at) VALUES ($1, $2, $3, now())", tenant, browser, customer)
        .execute(&pool).await.unwrap();

    let known = Event {
        browser_id: Some(browser),
        referrer: Some("example.net".into()),
        ..event()
    };
    let anonymous = event();
    let unresolved = Event {
        browser_id: Some(Uuid::new_v4()),
        ..event()
    };
    assert_eq!(
        insert_batch(&pool, &[known.clone(), known.clone(), anonymous.clone()])
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        insert_batch(&pool, &[known.clone(), unresolved])
            .await
            .unwrap(),
        1
    );
    let foreign = Event {
        site: "other.example.com".into(),
        browser_id: Some(browser),
        ..event()
    };
    assert_eq!(insert_batch(&pool, &[foreign]).await.unwrap(), 1);
    assert_eq!(insert_batch(&pool, &[]).await.unwrap(), 0);
    let row = sqlx::query!(
        "SELECT customer_id, referrer, browser_family FROM events WHERE client_id = $1",
        known.client_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.customer_id, Some(customer));
    assert_eq!(row.referrer.as_deref(), Some("example.net"));
    assert_eq!(row.browser_family, BrowserFamily::Safari.code());
    assert_eq!(
        sqlx::query_scalar!("SELECT COUNT(*) FROM events WHERE customer_id IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap(),
        Some(3)
    );
}

#[sqlx::test]
async fn ingest_flush_and_shutdown_drain(pool: PgPool) {
    workspace(&pool, &["example.com"]).await;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let ingest = Ingest::spawn(
        pool.clone(),
        IngestConfig {
            queue: 4,
            batch: 3,
            flush: Duration::from_secs(60),
        },
        &tracker,
        cancel.clone(),
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        for _ in 0..8 {
            ingest.submit(event()).await.unwrap();
        }
        ingest.flush().await.unwrap();
        assert_eq!(count(&pool).await, 8);
        for _ in 0..4 {
            ingest.submit(event()).await.unwrap();
        }
        cancel.cancel();
        tracker.close();
        tracker.wait().await;
        assert_eq!(count(&pool).await, 12);
        assert!(matches!(
            ingest.try_submit(event()),
            Err(IngestError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[sqlx::test]
async fn ingest_rejects_full_queue(pool: PgPool) {
    workspace(&pool, &["example.com"]).await;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let ingest = Ingest::spawn(
        pool,
        IngestConfig {
            queue: 1,
            batch: 1,
            flush: Duration::from_secs(60),
        },
        &tracker,
        cancel.clone(),
    );
    // SQLx runs the test on a current-thread runtime. The writer hasn't been polled yet.
    ingest.try_submit(event()).unwrap();
    assert!(matches!(ingest.try_submit(event()), Err(IngestError::Full)));
    cancel.cancel();
    tracker.close();
    tokio::time::timeout(Duration::from_secs(2), tracker.wait())
        .await
        .unwrap();
}

async fn count(pool: &PgPool) -> i64 {
    sqlx::query_scalar!(r#"SELECT COUNT(*) AS "count!" FROM events"#)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn ingest_reports_failed_batch_and_continues(pool: PgPool) {
    workspace(&pool, &["example.com"]).await;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let ingest = Ingest::spawn(
        pool.clone(),
        IngestConfig {
            queue: 4,
            batch: 3,
            flush: Duration::from_secs(60),
        },
        &tracker,
        cancel.clone(),
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        ingest
            .submit(Event {
                path: "invalid\0text".into(),
                ..event()
            })
            .await
            .unwrap();
        assert!(matches!(
            ingest.flush().await,
            Err(IngestError::WriteFailed)
        ));
        assert_eq!(count(&pool).await, 0);
        ingest.submit(event()).await.unwrap();
        ingest.flush().await.unwrap();
        assert_eq!(count(&pool).await, 1);
        cancel.cancel();
        tracker.close();
        tracker.wait().await;
    })
    .await
    .unwrap();
}
