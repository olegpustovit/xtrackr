use super::*;

pub(super) fn local_database(url: &str, names: &[&str]) -> Result<PgConnectOptions> {
    let options: PgConnectOptions = url
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid PostgreSQL URL"))?;
    ensure!(
        options.get_socket().is_none()
            && matches!(
                options.get_host(),
                "localhost" | "127.0.0.1" | "::1" | "172.17.0.1"
            )
            && options.get_database().is_some_and(|db| names.contains(&db)),
        "use a local PostgreSQL URL for {}",
        names.join(" or ")
    );
    Ok(options)
}

async fn settings(pool: &PgPool) -> Result<serde_json::Value> {
    let mut conn = pool.acquire().await?;
    let synchronous_commit = sqlx::query_scalar!("SHOW synchronous_commit")
        .fetch_one(&mut *conn)
        .await?;
    let fsync = sqlx::query_scalar!("SHOW fsync")
        .fetch_one(&mut *conn)
        .await?;
    let wal_sync_method = sqlx::query_scalar!("SHOW wal_sync_method")
        .fetch_one(&mut *conn)
        .await?;
    let full_page_writes = sqlx::query_scalar!("SHOW full_page_writes")
        .fetch_one(&mut *conn)
        .await?;
    let server_version = sqlx::query_scalar!("SHOW server_version")
        .fetch_one(&mut *conn)
        .await?;
    ensure!(
        matches!(
            synchronous_commit.as_deref(),
            Some("on" | "local" | "remote_write" | "remote_apply")
        ) && fsync.as_deref() == Some("on")
            && full_page_writes.as_deref() == Some("on"),
        "durable benchmark requires synchronous commit, fsync=on and full_page_writes=on"
    );
    Ok(
        json!({"synchronous_commit": synchronous_commit, "fsync": fsync, "wal_sync_method": wal_sync_method,
        "full_page_writes": full_page_writes, "server_version": server_version}),
    )
}

pub(super) async fn committed(pool: &PgPool, config: &Config<'_>) -> Result<i64> {
    // These UUID bounds cover this seed and exactly the requested index range.
    Ok(sqlx::query_scalar!(
        "SELECT count(*) AS \"count!\" FROM events WHERE client_id BETWEEN $1 AND $2 AND site = $3",
        event_id(config.seed, 0),
        event_id(config.seed, config.events - 1),
        config.site
    )
    .fetch_one(pool)
    .await?)
}

const REPEATS: usize = 5;

fn spread(values: impl Iterator<Item = f64>) -> serde_json::Value {
    let (sum, min, max) = values.fold(
        (0., f64::INFINITY, f64::NEG_INFINITY),
        |(sum, min, max), value| (sum + value, min.min(value), max.max(value)),
    );
    json!({"mean": sum / REPEATS as f64, "min": min, "max": max})
}

fn command() -> Vec<String> {
    let mut redact = false;
    std::env::args()
        .map(|arg| {
            let value = if redact {
                "<redacted>".into()
            } else {
                arg.clone()
            };
            redact = arg == "--database-url" && !redact;
            value
        })
        .collect()
}

pub(super) async fn run(mut config: Config<'_>) -> Result<()> {
    let first_seed = config.seed;
    ensure!(
        first_seed.checked_add((REPEATS - 1) as u64).is_some(),
        "seed range overflows"
    );
    let options = local_database(config.database_url, &["xtrackr_bench"])?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .map_err(|_| anyhow::anyhow!("could not connect to local benchmark database"))?;
    let mut guard = pool.acquire().await?;
    let locked = sqlx::query_scalar!("SELECT pg_try_advisory_lock(1481921106, 1) AS \"locked!\"")
        .fetch_one(&mut *guard)
        .await?;
    ensure!(locked, "another benchmark is using this database");
    let postgres = settings(&pool).await?;
    if config.mode == Mode::Core {
        xtrackr_core::db::MIGRATOR.run(&pool).await?;
        core::prepare(&config, &pool).await?;
    }
    let machine = process::machine()?;
    let mut runs = Vec::new();
    let mut rates = Vec::new();
    let mut latencies = Vec::new();
    let mode = if config.mode == Mode::Core {
        "core"
    } else {
        "http"
    };
    let latency_kind = if config.mode == Mode::Core {
        "submit_group_to_flush"
    } else {
        "http_request"
    };
    let mut summary = format!(
        "# RQ3 {mode} benchmark\n\n| Run | Seed | Committed | Seconds | Events/s | p50 ms | p95 ms | p99 ms |\n|---:|---:|---:|---:|---:|---:|---:|---:|\n"
    );
    use std::fmt::Write as _;
    for i in 0..REPEATS {
        config.seed = first_seed + i as u64;
        ensure!(
            committed(&pool, &config).await? == 0,
            "seed already present for benchmark site"
        );
        let pg_before = process::docker_memory(config.postgres_container).await?;
        let load_before = process::loadavg()?;
        let (mut measured, server) = match config.mode {
            Mode::Core => (core::run(&config, &pool).await?, None),
            Mode::Http => http::run(&config, &pool).await?,
        };
        let load_after = process::loadavg()?;
        let pg_after = process::docker_memory(config.postgres_container).await?;
        let [p50, p95, p99] = percentiles(&mut measured.samples);
        let seconds = measured.elapsed.as_secs_f64();
        let count = measured.committed;
        let rate = count as f64 / seconds;
        rates.push(rate);
        latencies.push([p50, p95, p99]);
        writeln!(
            summary,
            "| {} | {} | {count} | {seconds:.6} | {rate:.2} | {p50:.3} | {p95:.3} | {p99:.3} |",
            i + 1,
            config.seed
        )?;
        runs.push(json!({
            "run": i+1, "seed": config.seed, "committed_events": count, "elapsed_seconds": seconds,
            "committed_events_per_second": rate, "latency_ms": {"samples": measured.samples.len(), "p50": p50, "p95": p95, "p99": p99},
            "loadavg": {"before": load_before, "after": load_after},
            "xtrackr_process": server.unwrap_or_else(|| process::report(measured.before, measured.after)),
            "postgres_memory": {"before": pg_before, "after": pg_after},
        }));
    }
    let mut aggregate = serde_json::Map::new();
    for (name, value) in [
        ("committed_events_per_second", spread(rates.into_iter())),
        ("p50_ms", spread(latencies.iter().map(|p| p[0]))),
        ("p95_ms", spread(latencies.iter().map(|p| p[1]))),
        ("p99_ms", spread(latencies.iter().map(|p| p[2]))),
    ] {
        if aggregate.is_empty() {
            summary.push_str("\n| Metric | Mean | Min | Max |\n|---|---:|---:|---:|\n");
        }
        writeln!(
            summary,
            "| {name} | {:.3} | {:.3} | {:.3} |",
            value["mean"].as_f64().unwrap_or_default(),
            value["min"].as_f64().unwrap_or_default(),
            value["max"].as_f64().unwrap_or_default()
        )?;
        aggregate.insert(name.into(), value);
    }
    writeln!(
        summary,
        "\nPostgreSQL settings: {postgres}\n\nLatency unit: {latency_kind}. PostgreSQL memory: Docker stats container memory usage. JSON contains per-run host load and process samples."
    )?;
    let report = json!({"mode": mode, "command": command(), "machine": machine,
        "xtrackr_git_sha": option_env!("XTRACKR_BUILD_SHA"), "postgresql": postgres,
        "postgres_memory_method": "docker stats MemUsage, usage / limit", "postgres_container": config.postgres_container,
        "requested_events_per_run": config.events, "latency_kind": latency_kind, "runs": runs, "aggregate": aggregate});
    let output = serde_json::to_string_pretty(&report)? + "\n";
    if let Some(path) = config.out {
        std::fs::write(path, &output).context("write benchmark JSON")?;
        std::fs::write(format!("{path}.md"), summary).context("write benchmark Markdown")?;
    } else {
        eprint!("{summary}");
    }
    print!("{output}");
    Ok(())
}
