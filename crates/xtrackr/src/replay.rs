//! Offline replay through the production components, using a dedicated database.
mod metrics;
mod simulation;

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::mpsc;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use xtrackr_core::components::{
    event::{Ingest, IngestConfig},
    identity::{IdentifierHasher, IdentifierKind, Identity},
    order::{self, OrderReport, OrderSource},
};

use simulation::{Session, Step};

const SITE: &str = "replay.example.test";
const CHECKOUT_SITE: &str = "checkout.replay.example.test";
const MAX_LINE_BYTES: u64 = 8 * 1024 * 1024;
const USAGE: &str = "xtrackr replay --database-url URL --input FILE --out FILE --mode fpta|baseline [--reset] [--seed N] [--limit N] [--ts-unit ms|s] [--p-safari P] [--p-refuse P] [--p-inapp P] [--p-login P] [--p-xdomain P] [--p-link-carry P] [--webhook N]";

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Fpta,
    Baseline,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum TimestampUnit {
    Ms,
    S,
}

impl TimestampUnit {
    fn millis(self) -> i64 {
        match self {
            Self::Ms => 1,
            Self::S => 1_000,
        }
    }
}

#[derive(Serialize)]
struct Config {
    #[serde(skip_serializing)]
    database_url: String,
    input: PathBuf,
    out: PathBuf,
    mode: Mode,
    ts_unit: TimestampUnit,
    reset: bool,
    limit: Option<u64>,
    seed: u64,
    p_safari: f64,
    p_refuse: f64,
    p_inapp: f64,
    p_login: f64,
    p_xdomain: f64,
    p_link_carry: f64,
    webhook: Option<u32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            database_url: String::new(),
            input: PathBuf::new(),
            out: PathBuf::new(),
            mode: Mode::Fpta,
            ts_unit: TimestampUnit::Ms,
            reset: false,
            limit: None,
            seed: 0,
            p_safari: 0.25,
            p_refuse: 0.05,
            p_inapp: 0.10,
            p_login: 0.10,
            p_xdomain: 0.20,
            p_link_carry: 0.90,
            webhook: None,
        }
    }
}

impl Config {
    fn parse(args: &[String]) -> Result<Self> {
        let mut config = Self::default();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            if flag == "--reset" {
                config.reset = true;
                continue;
            }
            let value = args
                .next()
                .filter(|s| !s.starts_with("--"))
                .with_context(|| format!("missing value for {flag}"))?;
            match flag {
                "--database-url" => config.database_url = value.into(),
                "--input" => config.input = value.into(),
                "--out" => config.out = value.into(),
                "--mode" => {
                    config.mode = match value {
                        "fpta" => Mode::Fpta,
                        "baseline" => Mode::Baseline,
                        _ => bail!("--mode must be fpta or baseline"),
                    }
                }
                "--ts-unit" => {
                    config.ts_unit = match value {
                        "ms" => TimestampUnit::Ms,
                        "s" => TimestampUnit::S,
                        _ => bail!("--ts-unit must be ms or s"),
                    }
                }
                "--seed" => config.seed = value.parse().context("invalid --seed")?,
                "--limit" => config.limit = Some(value.parse().context("invalid --limit")?),
                "--webhook" => {
                    let retries: u32 = value.parse().context("invalid --webhook")?;
                    ensure!(
                        retries <= i32::MAX as u32 - 2,
                        "--webhook exceeds the order report counter"
                    );
                    config.webhook = Some(retries);
                }
                "--p-safari" => config.p_safari = probability(flag, value)?,
                "--p-refuse" => config.p_refuse = probability(flag, value)?,
                "--p-inapp" => config.p_inapp = probability(flag, value)?,
                "--p-login" => config.p_login = probability(flag, value)?,
                "--p-xdomain" => config.p_xdomain = probability(flag, value)?,
                "--p-link-carry" => config.p_link_carry = probability(flag, value)?,
                _ => bail!("unknown option {flag}"),
            }
        }
        ensure!(
            !config.database_url.is_empty()
                && !config.input.as_os_str().is_empty()
                && !config.out.as_os_str().is_empty(),
            "{USAGE}"
        );
        Ok(config)
    }
}

fn probability(flag: &str, value: &str) -> Result<f64> {
    let probability: f64 = value.parse().with_context(|| format!("invalid {flag}"))?;
    ensure!(
        (0.0..=1.0).contains(&probability),
        "{flag} must be in [0, 1]"
    );
    Ok(probability)
}

pub async fn run(args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let config = Config::parse(args)?;
    let start = Instant::now();
    let input = File::open(&config.input).context("open replay input")?;
    if let Ok(output) = config.out.canonicalize() {
        ensure!(
            config.input.canonicalize()? != output,
            "--out must differ from --input"
        );
    }
    let pool = xtrackr_core::db::connect(&config.database_url, 4)
        .await
        .context("connect replay database")?;
    let (mut truth, tenant_id) = metrics::Truth::prepare(&pool, config.reset).await?;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let ingest = Ingest::spawn(
        pool.clone(),
        IngestConfig {
            queue: 4096,
            batch: 256,
            flush: Duration::from_millis(25),
        },
        &tracker,
        cancel.clone(),
    );
    let identity = Identity::new(
        pool.clone(),
        IdentifierHasher::new(b"xtrackr-replay-synthetic-v1"),
        None,
    );

    let (send, mut receive) = mpsc::channel(1);
    let limit = config.limit;
    let reader = tokio::task::spawn_blocking(move || read_sessions(input, limit, send));
    let replayed = async {
        while let Some((line, session)) = receive.recv().await {
            let user = session.session;
            let steps = simulation::simulate(&config, session)
                .with_context(|| format!("simulate line {line}, session {user}"))?;
            truth
                .remember(user, &steps)
                .await
                .with_context(|| format!("store truth for session {user}"))?;
            replay_session(&pool, &ingest, &identity, tenant_id, &config, user, steps)
                .await
                .with_context(|| format!("replay session {user}"))?;
        }
        ingest.flush().await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    drop(receive);
    cancel.cancel();
    tracker.close();
    tracker.wait().await;
    let read = reader.await;
    replayed?;
    let sessions = read.context("join replay input reader")??;
    let metrics = truth.measure(tenant_id, config.mode).await?;
    let wall_seconds = start.elapsed().as_secs_f64();
    let output = serde_json::json!({
        "config": config,
        "sessions": sessions,
        "metrics": metrics,
        "wall_seconds": wall_seconds,
        "events_per_second": metrics.true_events as f64 / wall_seconds,
    });
    tokio::task::spawn_blocking(move || -> Result<()> {
        let file = File::create(&config.out).context("create replay results")?;
        let mut output_file = std::io::BufWriter::new(file);
        serde_json::to_writer_pretty(&mut output_file, &output)?;
        use std::io::Write;
        writeln!(output_file)?;
        output_file.flush()?;
        Ok(())
    })
    .await
    .context("join replay results writer")??;
    Ok(())
}

fn read_sessions(
    file: File,
    limit: Option<u64>,
    send: mpsc::Sender<(u64, Session)>,
) -> Result<u64> {
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut sessions = 0;
    while limit.is_none_or(|limit| sessions < limit) {
        line.clear();
        let number = sessions + 1;
        let bytes = reader
            .by_ref()
            .take(MAX_LINE_BYTES + 1)
            .read_line(&mut line)
            .with_context(|| format!("read line {number}"))?;
        if bytes == 0 {
            break;
        }
        ensure!(
            bytes as u64 <= MAX_LINE_BYTES,
            "line {number} exceeds 8 MiB"
        );
        let session =
            serde_json::from_str(&line).with_context(|| format!("parse line {number}"))?;
        if send.blocking_send((number, session)).is_err() {
            break;
        }
        sessions += 1;
    }
    Ok(sessions)
}

async fn replay_session(
    pool: &PgPool,
    ingest: &Ingest,
    identity: &Identity,
    tenant_id: i64,
    config: &Config,
    user: i64,
    steps: Vec<Step>,
) -> Result<()> {
    let email = format!("user{user}@example.test");
    let identifiers = [(IdentifierKind::Email, email.as_str())];
    for Step {
        event,
        login,
        pixel_index,
    } in steps
    {
        if let Some(order_id) = &event.order_id {
            if let Some(browser) = login {
                ingest.flush().await?;
                identity
                    .identify(tenant_id, &[browser], &identifiers, event.ts)
                    .await?;
            }
            let customer_id = if config.mode == Mode::Fpta {
                ingest.flush().await?;
                Some(
                    identity
                        .identify(
                            tenant_id,
                            event.browser_id.as_slice(),
                            &identifiers,
                            event.ts,
                        )
                        .await?
                        .customer_id,
                )
            } else {
                None
            };
            let mut report = OrderReport {
                site: SITE.into(),
                order_id: order_id.clone(),
                source: OrderSource::Pixel,
                at: event.ts,
                browser_id: event.browser_id,
                customer_id,
                path: Some(event.path.clone()),
                value_cents: None,
                currency: None,
                referrer: None,
                utm_source: None,
                utm_medium: None,
                utm_campaign: None,
            };
            ingest.submit(event).await?;
            let reports = config.webhook.map_or(1, |retries| retries + 2);
            let pixel_browser = report.browser_id;
            let pixel_path = report.path.take();
            for index in 0..reports {
                let pixel = index == pixel_index;
                report.source = if pixel {
                    OrderSource::Pixel
                } else {
                    OrderSource::Webhook
                };
                report.browser_id = if pixel { pixel_browser } else { None };
                report.path = if pixel { pixel_path.clone() } else { None };
                order::record(pool, &report).await?;
            }
        } else {
            let at = event.ts;
            ingest.submit(event).await?;
            if let Some(browser) = login {
                ingest.flush().await?;
                identity
                    .identify(tenant_id, &[browser], &identifiers, at)
                    .await?;
            }
        }
    }
    Ok(())
}
