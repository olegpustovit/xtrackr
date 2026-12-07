//! Ingest throughput and latency benchmark.
mod core;
mod http;
mod process;

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

const USAGE: &str = "xtrackr bench --mode core|http [--events N] [--concurrency N] [--seed N]
    [--site HOST] [--out FILE] [--database-url URL]
    core: [--reset] [--batch N] [--queue N] [--flush MS]
    http: --url http://HOST[:PORT] [--per-request N] [--server-pid PID]";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Core,
    Http,
}

struct Config<'a> {
    mode: Mode,
    events: usize,
    concurrency: usize,
    seed: u64,
    site: &'a str,
    out: Option<&'a str>,
    database_url: Option<&'a str>,
    reset: bool,
    batch: usize,
    queue: usize,
    flush: Duration,
    url: Option<&'a str>,
    per_request: usize,
    server_pid: Option<u32>,
}

impl<'a> Config<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let mut flags = std::collections::BTreeMap::new();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            let value = if flag == "--reset" {
                ""
            } else {
                args.next()
                    .filter(|value| !value.starts_with("--"))
                    .context("expected option value")?
            };
            ensure!(
                flags.insert(flag, value).is_none(),
                "duplicate benchmark option"
            );
        }
        let mode = match flags.remove("--mode") {
            Some("core") => Mode::Core,
            Some("http") => Mode::Http,
            _ => bail!("specify --mode core or --mode http"),
        };
        let site = flags.remove("--site").unwrap_or("example.com");
        ensure!(
            !site.is_empty()
                && site.len() <= 253
                && site
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'),
            "invalid --site hostname"
        );
        let mut config = Self {
            mode,
            events: number(flags.remove("--events"), "--events", 100_000)?,
            concurrency: number(flags.remove("--concurrency"), "--concurrency", 4)?,
            seed: flags
                .remove("--seed")
                .unwrap_or("1")
                .parse()
                .context("invalid --seed")?,
            site,
            out: flags.remove("--out"),
            database_url: flags.remove("--database-url"),
            reset: false,
            batch: 1_000,
            queue: 8_192,
            flush: Duration::from_millis(50),
            url: None,
            per_request: 50,
            server_pid: None,
        };
        ensure!(
            config.events as u64 <= 1 << 58,
            "--events exceeds event ID capacity"
        );
        match mode {
            Mode::Core => {
                config.reset = flags.remove("--reset").is_some();
                config.batch = number(flags.remove("--batch"), "--batch", config.batch)?;
                config.queue = number(flags.remove("--queue"), "--queue", config.queue)?;
                ensure!(
                    config.queue <= tokio::sync::Semaphore::MAX_PERMITS,
                    "--queue exceeds Tokio capacity"
                );
                config.flush =
                    Duration::from_millis(number(flags.remove("--flush"), "--flush", 50)? as u64);
            }
            Mode::Http => {
                config.url = Some(flags.remove("--url").context("HTTP mode requires --url")?);
                config.per_request = number(
                    flags.remove("--per-request"),
                    "--per-request",
                    config.per_request,
                )?;
                ensure!(config.per_request <= 50, "--per-request must be at most 50");
                config.server_pid = flags
                    .remove("--server-pid")
                    .map(|pid| {
                        let pid: u32 = pid.parse().context("invalid --server-pid")?;
                        ensure!(pid > 0, "--server-pid must be positive");
                        Ok::<_, anyhow::Error>(pid)
                    })
                    .transpose()?;
            }
        }
        ensure!(
            flags.is_empty(),
            "unknown or mode-incompatible benchmark option"
        );
        Ok(config)
    }

    fn ranges(&self, unit: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        let units = self.events.div_ceil(unit);
        let workers = self.concurrency.min(units);
        let quotient = units / workers;
        let remainder = units % workers;
        (0..workers).map(move |i| {
            let first = i * quotient + i.min(remainder);
            let last = (i + 1) * quotient + (i + 1).min(remainder);
            first * unit..last.saturating_mul(unit).min(self.events)
        })
    }
}

fn number(value: Option<&str>, flag: &str, default: usize) -> Result<usize> {
    let value = value
        .map_or(Ok(default), str::parse)
        .with_context(|| format!("invalid {flag}"))?;
    ensure!(value > 0, "{flag} must be positive");
    Ok(value)
}

fn event_id(seed: u64, index: usize) -> Uuid {
    // Place 64 seed bits and 58 index bits around the UUID version and variant.
    let high = (seed & !0xffff) | ((seed & 0xfff0) >> 4);
    let low = ((seed & 0xf) << 58) | index as u64;
    uuid::Builder::from_random_bytes(((u128::from(high) << 64) | u128::from(low)).to_be_bytes())
        .into_uuid()
}

struct Measurement {
    elapsed: Duration,
    samples: Vec<Duration>,
    before: process::Snapshot,
    after: process::Snapshot,
}

fn percentiles(samples: &mut [Duration]) -> [f64; 3] {
    samples.sort_unstable();
    [50, 95, 99].map(|p| {
        let index = (samples.len() as u128 * p).div_ceil(100).saturating_sub(1) as usize;
        samples
            .get(index)
            .map_or(0.0, |sample| sample.as_secs_f64() * 1000.0)
    })
}

async fn postgres_version(pool: &PgPool) -> Result<String> {
    sqlx::query_scalar("SELECT current_setting('server_version')")
        .fetch_one(pool)
        .await
        .context("read PostgreSQL server_version")
}

#[allow(dead_code, reason = "the CLI dispatch is wired on the server branch")]
pub async fn run(args: &[String]) -> Result<()> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let config = Config::parse(args)?;
    let (mut measured, postgres, server) = match config.mode {
        Mode::Core => core::run(&config).await?,
        Mode::Http => {
            let postgres = if let Some(url) = config.database_url {
                let pool = PgPoolOptions::new()
                    .max_connections(1)
                    .connect(url)
                    .await
                    .map_err(|_| anyhow::anyhow!("could not connect to PostgreSQL"))?;
                Some(postgres_version(&pool).await?)
            } else {
                None
            };
            let (measured, server) = http::run(&config).await?;
            (measured, postgres, server)
        }
    };
    let [p50, p95, p99] = percentiles(&mut measured.samples);
    let seconds = measured.elapsed.as_secs_f64();
    let mut redact = false;
    let command: Vec<_> = std::env::args_os()
        .map(|arg| {
            let arg = arg.to_string_lossy();
            let value = if redact {
                "<redacted>".into()
            } else {
                arg.to_string()
            };
            redact = arg == "--database-url" && !redact;
            value
        })
        .collect();
    let report = json!({
        "mode": match config.mode { Mode::Core => "core", Mode::Http => "http" },
        "command": command,
        "machine": process::machine()?,
        "versions": {
            "xtrackr_git_sha": option_env!("XTRACKR_BUILD_SHA"),
            "postgresql": postgres,
        },
        "events": config.events,
        "elapsed_seconds": seconds,
        "events_per_second": config.events as f64 / seconds,
        "latency_ms": {
            "kind": match config.mode { Mode::Core => "submit_group_to_flush", Mode::Http => "http_request" },
            "samples": measured.samples.len(), "p50": p50, "p95": p95, "p99": p99,
        },
        "process": process::report(measured.before, measured.after),
        "server_process": server,
    });
    let output = serde_json::to_string_pretty(&report)?
        + "
";
    if let Some(path) = config.out {
        std::fs::write(path, &output).context("write benchmark report")?;
    }
    print!("{output}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        let mut samples: Vec<_> = (1..=100).rev().map(Duration::from_millis).collect();
        assert_eq!(percentiles(&mut samples), [50.0, 95.0, 99.0]);
        assert_eq!(percentiles(&mut samples[..1]), [1.0; 3]);
    }

    #[test]
    fn parse_and_partition_http_options() {
        let args = [
            "--mode",
            "http",
            "--url",
            "http://localhost",
            "--events",
            "103",
            "--per-request",
            "50",
        ]
        .map(str::to_owned);
        let config = Config::parse(&args).unwrap();
        assert_eq!(
            config.ranges(config.per_request).collect::<Vec<_>>(),
            [0..50, 50..100, 100..103]
        );
        let mut invalid = args.to_vec();
        invalid.push("--reset".into());
        assert!(Config::parse(&invalid).is_err());
    }
}
