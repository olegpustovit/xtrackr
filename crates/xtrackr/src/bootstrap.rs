//! Composition: pool, ingest writer, identity, accounts, retention, HTTP server and graceful shutdown.
use std::time::Duration;

use anyhow::Context;
use chrono::Utc;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use xtrackr_core::components::account::{Accounts, SiteDirectory};
use xtrackr_core::components::event::{Ingest, IngestConfig};
use xtrackr_core::components::identity::{IdentifierHasher, Identity};
use xtrackr_core::components::retention;
use xtrackr_core::db;

use crate::config::Config;
use crate::handlers::App;
use crate::routes;

const RETENTION_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn serve() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let pool = db::connect(&config.database_url, config.pool)
        .await
        .context("connect to PostgreSQL")?;
    #[cfg(feature = "insights")]
    xtrackr_insights::migrate(&pool)
        .await
        .context("apply insights migrations")?;

    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    // The writer is stopped only after the HTTP server has finished its in-flight requests,
    // so nothing accepted is rejected as "closed" during shutdown.
    let ingest_stop = CancellationToken::new();
    let ingest = Ingest::spawn(
        pool.clone(),
        IngestConfig {
            queue: config.queue,
            batch: config.batch,
            flush: config.flush,
        },
        &tracker,
        ingest_stop.clone(),
    );
    let identity = Identity::new(
        pool.clone(),
        IdentifierHasher::new(&config.id_key),
        config.phone_cc.clone(),
    );
    let sites = SiteDirectory::load(&pool).await.context("load sites")?;
    tracker.spawn(retention_task(
        pool.clone(),
        config.retention_days,
        cancel.clone(),
    ));

    #[allow(unused_mut)]
    let mut app = App::new(
        &config,
        pool.clone(),
        ingest,
        identity,
        sites,
        tracker.clone(),
    )?;
    #[cfg(feature = "oidc")]
    {
        app.oidc = crate::handlers::oidc::setup(&config).await;
    }
    let oidc = app.oidc_label().is_some();
    let app = std::sync::Arc::new(app);
    let listener = TcpListener::bind(config.addr)
        .await
        .with_context(|| format!("bind {}", config.addr))?;
    tracing::info!(addr = %config.addr, signup = config.signup_open, oidc, sha = env!("XTRACKR_BUILD_SHA"), "listening");

    let shutdown = cancel.clone();
    let served = axum::serve(listener, routes::router(app.clone()))
        .with_graceful_shutdown(async move {
            tokio::select! {
                () = wait_for_signal() => tracing::info!("shutting down"),
                () = shutdown.cancelled() => {}
            }
            shutdown.cancel();
        })
        .await;

    cancel.cancel();
    ingest_stop.cancel();
    tracker.close();
    if tokio::time::timeout(DRAIN_TIMEOUT, tracker.wait())
        .await
        .is_err()
    {
        tracing::warn!("background tasks did not finish within {DRAIN_TIMEOUT:?}");
    }
    // After the core writer, so core events are written first.
    #[cfg(feature = "insights")]
    app.insights.drain(DRAIN_TIMEOUT).await;
    pool.close().await;
    served.context("HTTP server")
}

async fn wait_for_signal() {
    let term = async {
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    let interrupt = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %e, "cannot listen for ctrl-c");
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        () = term => {}
        () = interrupt => {}
    }
}

/// Purge old rows and expired dashboard sessions once at startup and then daily.
async fn retention_task(pool: PgPool, days: u32, cancel: CancellationToken) {
    let accounts = Accounts::new(pool.clone());
    let mut tick = tokio::time::interval(RETENTION_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = tick.tick() => {}
        }
        let now = Utc::now();
        match cancel
            .run_until_cancelled(retention::purge(&pool, days, now))
            .await
        {
            None => return,
            Some(Ok(deleted)) => tracing::info!(deleted, days, "retention purge"),
            Some(Err(e)) => tracing::error!(error = %e, "retention purge failed"),
        }
        #[cfg(feature = "insights")]
        match cancel
            .run_until_cancelled(crate::insights::purge(
                &pool,
                now - chrono::TimeDelta::days(days.into()),
            ))
            .await
        {
            None => return,
            Some(Ok(deleted)) => tracing::info!(deleted, days, "insights retention purge"),
            Some(Err(e)) => tracing::error!(error = %e, "insights retention purge failed"),
        }
        match cancel
            .run_until_cancelled(accounts.purge_sessions(now))
            .await
        {
            None => return,
            Some(Ok(deleted)) => tracing::info!(deleted, "expired sessions purged"),
            Some(Err(e)) => tracing::error!(error = %e, "session purge failed"),
        }
    }
}
