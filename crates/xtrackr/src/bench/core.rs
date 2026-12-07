use anyhow::{Context, Result, ensure};
use chrono::Utc;
use tokio::task::JoinSet;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use xtrackr_core::components::event::{BrowserFamily, Event, Ingest, IngestConfig};

use super::{Config, Instant, Measurement, event_id, process, report};

pub(super) async fn prepare(config: &Config<'_>, pool: &sqlx::PgPool) -> Result<()> {
    if config.reset {
        sqlx::query(
            "TRUNCATE events, orders, browser_customers, identifiers, customers RESTART IDENTITY",
        )
        .execute(pool)
        .await
        .context("reset benchmark tables")?;
    } else {
        let empty: bool = sqlx::query_scalar(
            "SELECT NOT (EXISTS (SELECT 1 FROM events) OR EXISTS (SELECT 1 FROM orders)
            OR EXISTS (SELECT 1 FROM browser_customers) OR EXISTS (SELECT 1 FROM identifiers)
            OR EXISTS (SELECT 1 FROM customers))",
        )
        .fetch_one(pool)
        .await?;
        ensure!(
            empty,
            "benchmark tables contain data; use an empty database or --reset"
        );
    }

    sqlx::query!(
        "WITH tenant AS (
            INSERT INTO tenants (name, created_at)
            SELECT 'Benchmark', now() WHERE NOT EXISTS (SELECT 1 FROM sites WHERE host = $1)
            RETURNING id
         )
         INSERT INTO sites (host, tenant_id, created_at)
         SELECT $1, id, now() FROM tenant",
        config.site,
    )
    .execute(pool)
    .await
    .context("register benchmark site")?;

    Ok(())
}

pub(super) async fn run(config: &Config<'_>, pool: &sqlx::PgPool) -> Result<Measurement> {
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let ingest = Ingest::spawn(
        pool.clone(),
        IngestConfig {
            batch: config.batch,
            queue: config.queue,
            flush: config.flush,
        },
        &tracker,
        cancel.clone(),
    );
    let mut workers = JoinSet::new();
    let now = Utc::now();
    let ranges: Vec<_> = config
        .ranges(1)
        .map(|range| {
            let samples = Vec::with_capacity(range.len().div_ceil(config.batch));
            (range, samples)
        })
        .collect();
    let mut samples =
        Vec::with_capacity(ranges.iter().map(|(_, samples)| samples.capacity()).sum());
    let before = process::current()?;
    let start = Instant::now();
    for (mut range, mut samples) in ranges {
        let ingest = ingest.clone();
        let site = config.site.to_owned();
        let seed = config.seed;
        let batch = config.batch;
        workers.spawn(async move {
            while !range.is_empty() {
                let begin = Instant::now();
                for index in range.by_ref().take(batch) {
                    ingest
                        .submit(Event {
                            client_id: event_id(seed, index),
                            site: site.clone(),
                            browser_id: None,
                            session_id: None,
                            ts: now,
                            name: "pageview".to_owned(),
                            path: "/bench".to_owned(),
                            referrer: None,
                            utm_source: None,
                            utm_medium: None,
                            utm_campaign: None,
                            browser_family: BrowserFamily::Other,
                            order_id: None,
                            value_cents: None,
                            currency: None,
                        })
                        .await?;
                }
                ingest.flush().await?;
                samples.push(begin.elapsed());
            }
            Ok::<_, anyhow::Error>(samples)
        });
    }
    let result = async {
        while let Some(worker) = workers.join_next().await {
            samples.extend(worker??);
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let elapsed = start.elapsed();
    let after = process::current();
    workers.shutdown().await;
    cancel.cancel();
    tracker.close();
    tracker.wait().await;
    result?;
    let committed = report::committed(pool, config).await?;
    ensure!(
        committed as usize == config.events,
        "committed event count mismatch: expected {}, got {committed}",
        config.events
    );
    Ok(Measurement {
        elapsed,
        committed,
        samples,
        before,
        after: after?,
    })
}
