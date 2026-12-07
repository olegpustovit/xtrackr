//! RQ2 exercises the canonical order writer with reports shaped like the two handlers.
use anyhow::{Context, Result, ensure};
use chrono::{Duration, Utc};
use sqlx::PgPool;
use tokio::task::JoinSet;
use uuid::Uuid;
use xtrackr_core::components::order::{OrderReport, OrderSource, record};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Outcome {
    scenario: String,
    rows: usize,
    attribution_correct: bool,
    order_fields_correct: bool,
    delivery_metadata_correct: bool,
}

impl Outcome {
    pub(super) fn passed(&self) -> bool {
        self.rows == 1
            && self.attribution_correct
            && self.order_fields_correct
            && self.delivery_metadata_correct
    }
}

pub(super) async fn scenarios(pool: &PgPool) -> Result<Vec<Outcome>> {
    let site = format!("rq2-{}.example", Uuid::new_v4());
    let result = run_scenarios(pool, &site).await;
    sqlx::query!("DELETE FROM orders WHERE site = $1", site)
        .execute(pool)
        .await?;
    result
}

async fn run_scenarios(pool: &PgPool, site: &str) -> Result<Vec<Outcome>> {
    let mut outcomes = Vec::new();
    // Each bit chooses the source at that position. Equal retries are indistinguishable.
    for len in 2..=5 {
        for mask in 1..(1 << len) - 1 {
            let sequence: Vec<_> = (0..len).map(|pos| mask & (1 << pos) == 0).collect();
            let name: String = sequence
                .iter()
                .map(|&pixel| if pixel { 'P' } else { 'W' })
                .collect();
            outcomes.push(scenario(pool, site, name, &sequence, false).await?);
        }
    }
    for (name, sequence, concurrent) in [
        ("simultaneous P+W", &[true, false][..], true),
        (
            "simultaneous P+W+3 retries",
            &[true, false, true, false, true],
            true,
        ),
        ("lost pixel ack then retry", &[true, false, true], false),
        ("lost webhook ack then retry", &[false, true, false], false),
        ("pixel only", &[true], false),
        ("webhook only", &[false], false),
    ] {
        outcomes.push(scenario(pool, site, name.into(), sequence, concurrent).await?);
    }
    Ok(outcomes)
}

async fn scenario(
    pool: &PgPool,
    site: &str,
    name: String,
    sequence: &[bool],
    concurrent: bool,
) -> Result<Outcome> {
    let pixel = OrderReport {
        site: site.into(),
        order_id: name.clone(),
        source: OrderSource::Pixel,
        at: chrono::DateTime::from_timestamp(Utc::now().timestamp(), 0)
            .context("fixture timestamp")?,
        browser_id: Some(Uuid::new_v4()),
        customer_id: None,
        value_cents: Some(1234),
        currency: Some("USD".into()),
        path: Some("/checkout".into()),
        referrer: Some("search.example".into()),
        utm_source: Some("search".into()),
        utm_medium: Some("cpc".into()),
        utm_campaign: Some("winter".into()),
    };
    let webhook = OrderReport {
        site: site.into(),
        order_id: name.clone(),
        source: OrderSource::Webhook,
        at: pixel.at + Duration::seconds(1),
        browser_id: None,
        customer_id: Some(42),
        value_cents: Some(5678),
        currency: Some("EUR".into()),
        path: None,
        referrer: None,
        utm_source: None,
        utm_medium: None,
        utm_campaign: None,
    };
    let mut writes = JoinSet::new();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(sequence.len()));
    for &is_pixel in sequence {
        let incoming = if is_pixel { &pixel } else { &webhook };
        if concurrent {
            let (pool, incoming, barrier) = (pool.clone(), incoming.clone(), barrier.clone());
            writes.spawn(async move {
                barrier.wait().await;
                record(&pool, &incoming).await
            });
        } else {
            // Lost ack cases let the first write commit and redeliver the unchanged report.
            record(pool, incoming).await?;
        }
    }
    while let Some(write) = writes.join_next().await {
        write??;
    }
    let rows = sqlx::query!(
        "SELECT * FROM orders WHERE site = $1 AND order_id = $2",
        site,
        name
    )
    .fetch_all(pool)
    .await?;
    let has_pixel = sequence.contains(&true);
    let has_webhook = sequence.contains(&false);
    let attribution = if has_pixel { &pixel } else { &webhook };
    let authority = if has_webhook { &webhook } else { &pixel };
    let sources: Vec<_> = [
        has_pixel.then_some("pixel"),
        has_webhook.then_some("webhook"),
    ]
    .into_iter()
    .flatten()
    .collect();
    Ok(Outcome {
        scenario: name,
        rows: rows.len(),
        attribution_correct: matches!(rows.as_slice(), [row] if row.browser_id == attribution.browser_id
            && row.path == attribution.path && row.referrer == attribution.referrer && row.utm_source == attribution.utm_source
            && row.utm_medium == attribution.utm_medium && row.utm_campaign == attribution.utm_campaign),
        order_fields_correct: matches!(rows.as_slice(), [row] if row.customer_id == authority.customer_id
            && row.value_cents == authority.value_cents && row.currency == authority.currency),
        delivery_metadata_correct: matches!(rows.as_slice(), [row] if row.sources == sources
            && row.reports as usize == sequence.len() && row.first_seen == attribution.at && row.updated_at == authority.at),
    })
}

pub(super) async fn run(url: &str) -> Result<()> {
    let pool = xtrackr_core::db::connect(url, 6).await.map_err(|_| {
        anyhow::anyhow!("could not connect to or migrate local order scenario database")
    })?;
    let outcomes = scenarios(&pool).await?;
    println!("| Scenario | Rows | Attribution correct | Order fields correct | Delivery metadata correct |
|---|---:|---|---|---|");
    for o in &outcomes {
        println!(
            "| {} | {} | {} | {} | {} |",
            o.scenario,
            o.rows,
            o.attribution_correct,
            o.order_fields_correct,
            o.delivery_metadata_correct
        );
    }
    ensure!(
        outcomes.iter().all(Outcome::passed),
        "order scenario mismatch"
    );
    Ok(())
}
