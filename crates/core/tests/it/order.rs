use chrono::{Duration, Timelike, Utc};
use sqlx::PgPool;
use uuid::Uuid;
use xtrackr_core::components::{
    event::insert_batch,
    order::{OrderReport, OrderSource, record},
    retention::purge,
};

fn report() -> OrderReport {
    OrderReport {
        site: "example.com".into(),
        order_id: "order".into(),
        source: OrderSource::Pixel,
        at: Utc::now(),
        browser_id: Some(Uuid::new_v4()),
        customer_id: Some(12),
        value_cents: Some(1300),
        currency: Some("USD".into()),
        path: Some("/checkout".into()),
        referrer: Some("example.net".into()),
        utm_source: Some("search".into()),
        utm_medium: None,
        utm_campaign: Some("pixel".into()),
    }
}

fn permutations<const N: usize>(
    values: &mut [usize; N],
    index: usize,
    output: &mut Vec<[usize; N]>,
) {
    if index == N {
        output.push(*values);
        return;
    }
    for next in index..N {
        values.swap(index, next);
        permutations(values, index + 1, output);
        values.swap(index, next);
    }
}

#[sqlx::test]
async fn order_merges_in_every_delivery_order(pool: PgPool) {
    super::event::workspace(&pool, &["example.com"]).await;
    let mut pixel = report();
    pixel.at = pixel.at.with_nanosecond(0).unwrap();
    let webhook = OrderReport {
        source: OrderSource::Webhook,
        at: pixel.at + Duration::seconds(1),
        browser_id: Some(Uuid::new_v4()),
        customer_id: Some(42),
        value_cents: Some(1999),
        currency: Some("EUR".into()),
        path: Some("/webhook".into()),
        referrer: Some("webhook.example".into()),
        utm_source: Some("webhook".into()),
        utm_medium: Some("affiliate".into()),
        utm_campaign: Some("webhook".into()),
        ..pixel.clone()
    };
    let deliveries = [&pixel, &webhook, &pixel, &webhook, &pixel];
    let mut arrivals = Vec::new();
    permutations(&mut [0, 1, 2, 3, 4], 0, &mut arrivals);
    for (index, arrival) in arrivals.iter().enumerate() {
        for &delivery in arrival {
            let mut incoming = deliveries[delivery].clone();
            incoming.order_id = index.to_string();
            record(&pool, &incoming).await.unwrap();
        }
    }
    let rows = sqlx::query!("SELECT * FROM orders")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(rows.len(), arrivals.len());
    for row in rows {
        assert_eq!(row.site, pixel.site);
        assert_eq!(row.sources, ["pixel", "webhook"]);
        assert_eq!(row.reports, 5);
        assert_eq!(row.browser_id, pixel.browser_id);
        assert_eq!(row.customer_id, webhook.customer_id);
        assert_eq!(row.value_cents, webhook.value_cents);
        assert_eq!(row.currency, webhook.currency);
        assert_eq!(row.path, pixel.path);
        assert_eq!(row.referrer, pixel.referrer);
        assert_eq!(row.utm_source, pixel.utm_source);
        assert_eq!(row.utm_medium, webhook.utm_medium);
        assert_eq!(row.utm_campaign, pixel.utm_campaign);
        assert_eq!(row.first_seen, pixel.at);
        assert_eq!(row.updated_at, webhook.at);
    }
}

#[sqlx::test]
async fn retention_keeps_cutoff_and_newer_rows(pool: PgPool) {
    super::event::workspace(&pool, &["example.com"]).await;
    let now = Utc::now().with_nanosecond(0).unwrap();
    let cutoff = now - Duration::days(7);
    let old = cutoff - Duration::seconds(1);
    let retained_event = super::event::event();
    insert_batch(
        &pool,
        &[
            xtrackr_core::components::event::Event {
                ts: old,
                ..super::event::event()
            },
            xtrackr_core::components::event::Event {
                ts: cutoff,
                ..retained_event.clone()
            },
        ],
    )
    .await
    .unwrap();
    let mut pixel = report();
    pixel.at = old;
    record(&pool, &pixel).await.unwrap();
    pixel.at = now;
    record(&pool, &pixel).await.unwrap();
    pixel.order_id = "retained".into();
    pixel.at = cutoff;
    record(&pool, &pixel).await.unwrap();

    assert_eq!(purge(&pool, 7, now).await.unwrap(), 2);
    assert_eq!(
        sqlx::query_scalar!("SELECT client_id FROM events")
            .fetch_all(&pool)
            .await
            .unwrap(),
        [retained_event.client_id]
    );
    assert_eq!(
        sqlx::query_scalar!("SELECT order_id FROM orders")
            .fetch_all(&pool)
            .await
            .unwrap(),
        ["retained"]
    );
    assert_eq!(purge(&pool, 7, now).await.unwrap(), 0);
}
