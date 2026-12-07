//! Offline replay of OTTO sessions through the production components.
//! Each arm writes to its own workspace in one dedicated database; ground truth stays in memory.
mod arms;
mod config;
mod score;
mod world;

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use sqlx::{Connection, PgConnection, PgPool};
use tokio::sync::mpsc;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use uuid::Uuid;
use xtrackr_core::components::{
    event::{Ingest, IngestConfig},
    identity::{IdentifierHasher, Identity},
    order,
};

use arms::{Action, Hosts};
use config::{Arm, Cell, PurchaseUnit, SweepConfig};
use score::{Observed, Seen, Tally, TruthEvent, TruthPurchase};
use world::{Grouper, Session, SplitMix64, World};

const MAX_LINE_BYTES: u64 = 8 * 1024 * 1024;
/// Sessions per scoring batch: bounds memory and database round trips.
const BATCH_SESSIONS: u64 = 1024;
const USAGE: &str =
    "xtrackr replay run --database-url URL --config FILE --input FILE --out DIR [--limit N]
xtrackr replay sample --input FILE|- --out FILE --seed N --per-million N --sessions N";

pub async fn run(args: &[String]) -> Result<()> {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("run") => sweep(&flags(rest)?).await,
        Some("sample") => {
            let flags = flags(rest)?;
            tokio::task::spawn_blocking(move || sample(&flags))
                .await
                .context("join sampler")?
        }
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

fn flags(args: &[String]) -> Result<HashMap<String, String>> {
    let mut flags = HashMap::new();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let name = flag
            .strip_prefix("--")
            .with_context(|| format!("unexpected argument {flag}; {USAGE}"))?;
        let value = args
            .next()
            .with_context(|| format!("missing value for {flag}"))?;
        flags.insert(name.to_owned(), value.clone());
    }
    Ok(flags)
}

fn required<'a>(flags: &'a HashMap<String, String>, name: &str) -> Result<&'a str> {
    flags
        .get(name)
        .map(String::as_str)
        .with_context(|| format!("--{name} is required; {USAGE}"))
}

fn number<T: std::str::FromStr>(flags: &HashMap<String, String>, name: &str) -> Result<T> {
    required(flags, name)?
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid --{name}"))
}

/// Copy the first `sessions` input lines whose session ID hashes below the rate.
fn sample(flags: &HashMap<String, String>) -> Result<()> {
    let input = required(flags, "input")?;
    let out = PathBuf::from(required(flags, "out")?);
    let seed: u64 = number(flags, "seed")?;
    let per_million: u64 = number(flags, "per-million")?;
    let wanted: u64 = number(flags, "sessions")?;
    ensure!(
        per_million <= 1_000_000,
        "--per-million must be at most 1000000"
    );
    let reader: Box<dyn Read> = if input == "-" {
        Box::new(std::io::stdin().lock())
    } else {
        ensure!(Path::new(input) != out, "--out must differ from --input");
        Box::new(File::open(input).context("open sample input")?)
    };
    let mut reader = BufReader::with_capacity(1 << 20, reader);
    let mut writer = std::io::BufWriter::new(File::create(&out).context("create sample")?);
    #[derive(serde::Deserialize)]
    struct Key {
        session: i64,
    }
    let (mut line, mut read, mut kept) = (String::new(), 0_u64, 0_u64);
    while kept < wanted {
        line.clear();
        if reader.read_line(&mut line).context("read sample input")? == 0 {
            break;
        }
        read += 1;
        let key: Key = serde_json::from_str(&line).with_context(|| format!("parse line {read}"))?;
        if SplitMix64::keyed(seed, key.session, 0).next() % 1_000_000 < per_million {
            writer.write_all(line.as_bytes())?;
            if !line.ends_with('\n') {
                writer.write_all(b"\n")?;
            }
            kept += 1;
        }
    }
    writer.flush()?;
    println!("read {read} sessions, kept {kept}");
    Ok(())
}

/// Groups share no browser or identifier, so this many replay concurrently.
const CONCURRENT_GROUPS: usize = 16;

#[derive(Clone)]
struct Server {
    pool: PgPool,
    ingest: Ingest,
    retro: Identity,
    no_retro: Identity,
    tenants: HashMap<Arm, i64>,
}

struct Runner {
    server: Server,
    /// One writer per concurrent group, so an identify call only waits for its own events.
    ingests: Vec<Ingest>,
    // Holds the advisory lock for the whole sweep.
    _lock: PgConnection,
}

impl Runner {
    async fn new(
        pool: &PgPool,
        tracker: &TaskTracker,
        cancel: &CancellationToken,
        hasher: IdentifierHasher,
    ) -> Result<Self> {
        let (lock, tenants) = prepare(pool).await?;
        let ingests: Vec<Ingest> = (0..CONCURRENT_GROUPS)
            .map(|_| {
                let config = IngestConfig {
                    queue: 1024,
                    batch: 256,
                    flush: Duration::from_millis(25),
                };
                Ingest::spawn(pool.clone(), config, tracker, cancel.clone())
            })
            .collect();
        Ok(Self {
            server: Server {
                pool: pool.clone(),
                ingest: ingests[0].clone(),
                retro: Identity::new(pool.clone(), hasher.clone(), None),
                no_retro: Identity::new(pool.clone(), hasher, None).without_rehydration(),
                tenants,
            },
            ingests,
            _lock: lock,
        })
    }

    async fn flush(&self) -> Result<()> {
        for ingest in &self.ingests {
            ingest.flush().await?;
        }
        Ok(())
    }
}

/// Counts that do not depend on the arm.
#[derive(Default)]
struct WorldCounts {
    sessions: u64,
    groups: u64,
    events: u64,
    item_purchases: u64,
    generated_orders: u64,
    shared_device_users: u64,
    shared_email_users: u64,
    shared_phone_users: u64,
    reassigned_phone_users: u64,
    forwarded_link_users: u64,
    refusing_purchases: u64,
    adblock_purchases: u64,
}

#[derive(Default)]
struct ArmCounts {
    windows: Vec<Tally>,
    observed_purchases: u64,
    order_rows: i64,
    consent_identity_rows: u64,
}

struct GroupTruth {
    events: Vec<TruthEvent>,
    purchases: Vec<TruthPurchase>,
    refused_events: Vec<Uuid>,
}

async fn sweep(flags: &HashMap<String, String>) -> Result<()> {
    let config_path = required(flags, "config")?;
    let config_json = std::fs::read_to_string(config_path).context("read replay config")?;
    let config = SweepConfig::parse(&config_json)?;
    let input = PathBuf::from(required(flags, "input")?);
    let out = PathBuf::from(required(flags, "out")?);
    let limit: Option<u64> = flags
        .get("limit")
        .map(|value| value.parse().context("invalid --limit"))
        .transpose()?;
    std::fs::create_dir_all(&out).context("create output directory")?;
    std::fs::write(out.join("config.json"), &config_json)?;

    let pool = xtrackr_core::db::connect(
        required(flags, "database-url")?,
        CONCURRENT_GROUPS as u32 + 4,
    )
    .await
    .context("connect replay database")?;
    let tracker = TaskTracker::new();
    let cancel = CancellationToken::new();
    let hasher = IdentifierHasher::new(b"xtrackr-replay-synthetic-v1");
    let result = async {
        let runner = Runner::new(&pool, &tracker, &cancel, hasher).await?;
        let cells = config.cells();
        let mut csv = header(&config, &cells);
        let mut results = Vec::new();
        for (index, cell) in cells.iter().enumerate() {
            for &seed in &config.seeds {
                let start = Instant::now();
                let (counts, arms) = runner
                    .replay(&config, cell, seed, &input, limit)
                    .await
                    .with_context(|| format!("cell {index}, seed {seed}"))?;
                let wall = start.elapsed().as_secs_f64();
                for (arm, arm_counts) in config.arms.iter().zip(&arms) {
                    csv.push_str(&row(
                        &config, index, cell, seed, *arm, &counts, arm_counts, wall,
                    ));
                }
                eprintln!(
                    "cell {index} seed {seed}: {} sessions, {} events, {wall:.1} s",
                    counts.sessions, counts.events
                );
                results.push((index, arms));
            }
        }
        let summary = summary(&config, &cells, &results);
        std::fs::write(out.join("results.csv"), csv)?;
        std::fs::write(out.join("summary.md"), &summary)?;
        print!("{summary}");
        Ok::<(), anyhow::Error>(())
    }
    .await;
    cancel.cancel();
    tracker.close();
    tracker.wait().await;
    result
}

/// Lock the database and register one workspace with two sites per arm.
async fn prepare(pool: &PgPool) -> Result<(PgConnection, HashMap<Arm, i64>)> {
    let mut lock = pool.acquire().await?.detach();
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(730196213566726191)")
        .fetch_one(&mut lock)
        .await?;
    ensure!(locked, "another replay is using this database");
    let mut tenants = HashMap::new();
    for arm in [Arm::Pixel, Arm::Conventional, Arm::Fpta, Arm::FptaNoRetro] {
        let hosts = Hosts::of(arm);
        let name = format!("Replay {}", arm.name());
        let mut tx = lock.begin().await?;
        let tenant_id = sqlx::query_scalar!(
            r#"WITH existing AS (
                SELECT t.id FROM sites s JOIN tenants t ON t.id = s.tenant_id
                WHERE s.host = $1 AND t.name = $2
            ), created AS (
                INSERT INTO tenants (name, created_at)
                SELECT $2, now() WHERE NOT EXISTS (SELECT 1 FROM existing)
                RETURNING id
            )
            SELECT id AS "id!" FROM existing UNION ALL SELECT id FROM created"#,
            hosts.store,
            name,
        )
        .fetch_one(&mut *tx)
        .await?;
        let host_list = [hosts.store.as_str(), hosts.checkout.as_str()];
        sqlx::query!(
            "INSERT INTO sites (host, tenant_id, created_at)
             SELECT host, $1, now() FROM unnest($2::text[]) AS host
             ON CONFLICT (host) DO NOTHING",
            tenant_id,
            &host_list as _,
        )
        .execute(&mut *tx)
        .await?;
        let registered = sqlx::query_scalar!(
            r#"SELECT count(*) AS "count!" FROM sites WHERE tenant_id = $1 AND host = ANY($2)"#,
            tenant_id,
            &host_list as _,
        )
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            registered == 2,
            "replay sites belong to a different workspace"
        );
        tx.commit().await?;
        tenants.insert(arm, tenant_id);
    }
    Ok((lock, tenants))
}

impl Runner {
    async fn replay(
        &self,
        config: &SweepConfig,
        cell: &Cell,
        seed: u64,
        input: &Path,
        limit: Option<u64>,
    ) -> Result<(WorldCounts, Vec<ArmCounts>)> {
        let server = &self.server;
        self.flush().await?;
        sqlx::query(
            "TRUNCATE TABLE events, orders, browser_customers, identifiers, customers RESTART IDENTITY",
        )
        .execute(&server.pool)
        .await
        .context("reset replay tables")?;
        let losses = &cell.losses;
        let mut counts = WorldCounts::default();
        let mut arms: Vec<ArmCounts> = config
            .arms
            .iter()
            .map(|_| ArmCounts {
                windows: vec![Tally::default(); config.windows_days.len()],
                ..ArmCounts::default()
            })
            .collect();
        let file = File::open(input).context("open replay input")?;
        let (send, mut receive) = mpsc::channel(64);
        let reader = tokio::task::spawn_blocking(move || read_sessions(file, limit, send));
        let mut grouper = Grouper::new(seed);
        let mut batch = Vec::new();
        let mut batch_sessions = 0;
        let mut running = tokio::task::JoinSet::new();
        let replayed = async {
            loop {
                let next = receive.recv().await;
                let done = next.is_none();
                let group = match next {
                    Some(session) => grouper.push(session, losses),
                    None => std::mem::replace(&mut grouper, Grouper::new(seed)).finish(),
                };
                if let Some(members) = group {
                    batch_sessions += members.len() as u64;
                    let world = world::realise(
                        members,
                        losses,
                        seed,
                        config.purchase_unit,
                        config.ts_unit,
                    )?;
                    batch.push(truth(&world, &mut counts));
                    if running.len() >= CONCURRENT_GROUPS
                        && let Some(joined) = running.join_next().await
                    {
                        joined.context("join replay group")??;
                    }
                    let mut server = server.clone();
                    server.ingest =
                        self.ingests[counts.groups as usize % self.ingests.len()].clone();
                    let (arm_list, losses) = (config.arms.clone(), losses.clone());
                    running.spawn(async move {
                        for arm in arm_list {
                            server
                                .apply(arm, arms::project(arm, &world, &losses, seed))
                                .await?;
                        }
                        Ok::<(), anyhow::Error>(())
                    });
                }
                if batch_sessions >= BATCH_SESSIONS || (done && !batch.is_empty()) {
                    while let Some(joined) = running.join_next().await {
                        joined.context("join replay group")??;
                    }
                    self.flush().await?;
                    server.score(config, &mut batch, &mut arms).await?;
                    batch_sessions = 0;
                }
                if done {
                    break;
                }
            }
            Ok::<(), anyhow::Error>(())
        }
        .await;
        drop(receive);
        let read = reader.await.context("join replay input reader")?;
        replayed?;
        counts.sessions = read?;
        for (arm, arm_counts) in config.arms.iter().zip(&mut arms) {
            arm_counts.order_rows = sqlx::query_scalar!(
                r#"SELECT count(*) AS "count!" FROM orders WHERE site = $1"#,
                Hosts::of(*arm).store
            )
            .fetch_one(&server.pool)
            .await?;
        }
        Ok((counts, arms))
    }
}

impl Server {
    async fn apply(&self, arm: Arm, actions: Vec<Action>) -> Result<()> {
        let tenant = self.tenants[&arm];
        let identity = if arm == Arm::FptaNoRetro {
            &self.no_retro
        } else {
            &self.retro
        };
        for action in actions {
            match action {
                Action::Event(event) => self.ingest.submit(event).await?,
                Action::Identify {
                    browsers,
                    identifiers,
                    at,
                } => {
                    self.ingest.flush().await?;
                    let borrowed: Vec<_> =
                        identifiers.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    identity.identify(tenant, &browsers, &borrowed, at).await?;
                }
                Action::Order {
                    mut report,
                    identifiers,
                } => {
                    if !identifiers.is_empty() {
                        let borrowed: Vec<_> =
                            identifiers.iter().map(|(k, v)| (*k, v.as_str())).collect();
                        report.customer_id = Some(
                            identity
                                .identify(tenant, &[], &borrowed, report.at)
                                .await?
                                .customer_id,
                        );
                    }
                    order::record(&self.pool, &report).await?;
                }
            }
        }
        Ok(())
    }

    async fn score(
        &self,
        config: &SweepConfig,
        batch: &mut Vec<GroupTruth>,
        arms: &mut [ArmCounts],
    ) -> Result<()> {
        let windows: Vec<Option<i64>> = config
            .windows_days
            .iter()
            .map(|days| days.map(|days| i64::from(days) * 86_400_000))
            .collect();
        for (&arm, counts) in config.arms.iter().zip(arms.iter_mut()) {
            let client_ids: Vec<Uuid> = batch
                .iter()
                .flat_map(|group| &group.events)
                .map(|event| arms::client_id(arm, event.client_id))
                .collect();
            let order_ids: Vec<String> = batch
                .iter()
                .flat_map(|group| &group.purchases)
                .map(|purchase| purchase.order_id.clone())
                .collect();
            let mut observed = Observed::default();
            for row in sqlx::query!(
                "SELECT client_id, browser_id, customer_id FROM events WHERE client_id = ANY($1)",
                &client_ids,
            )
            .fetch_all(&self.pool)
            .await?
            {
                observed.events.insert(
                    arms::client_id(arm, row.client_id),
                    Seen {
                        browser: row.browser_id,
                        customer: row.customer_id,
                    },
                );
            }
            for row in sqlx::query!(
                "SELECT order_id, browser_id, customer_id FROM orders WHERE site = $1 AND order_id = ANY($2)",
                Hosts::of(arm).store,
                &order_ids,
            )
            .fetch_all(&self.pool)
            .await?
            {
                observed.orders.insert(
                    row.order_id,
                    Seen {
                        browser: row.browser_id,
                        customer: row.customer_id,
                    },
                );
            }
            for group in batch.iter() {
                for purchase in &group.purchases {
                    let row = observed.orders.get(&purchase.order_id);
                    counts.observed_purchases += u64::from(row.is_some());
                    counts.consent_identity_rows +=
                        u64::from(!purchase.consent && row.is_some_and(|seen| seen.identified()));
                    for (tally, window) in counts.windows.iter_mut().zip(&windows) {
                        let outcome = score::score(&group.events, purchase, &observed, *window);
                        tally.add(purchase, &outcome);
                    }
                }
                counts.consent_identity_rows += group
                    .refused_events
                    .iter()
                    .filter(|id| {
                        observed
                            .events
                            .get(id)
                            .is_some_and(|seen| seen.identified())
                    })
                    .count() as u64;
            }
        }
        batch.clear();
        Ok(())
    }
}

/// The oracle's view of one group, and the arm-independent counts.
fn truth(world: &World, counts: &mut WorldCounts) -> GroupTruth {
    counts.groups += 1;
    counts.events += world.steps.len() as u64;
    counts.item_purchases += world.item_purchases;
    counts.generated_orders += world.generated_orders;
    for user in &world.users {
        let c = user.collisions;
        counts.shared_device_users += u64::from(c.device);
        counts.shared_email_users += u64::from(c.email);
        counts.shared_phone_users += u64::from(c.phone);
        counts.reassigned_phone_users += u64::from(c.reassigned_phone);
        counts.forwarded_link_users += u64::from(c.forwarded_link);
    }
    let mut truth = GroupTruth {
        events: Vec::with_capacity(world.steps.len()),
        purchases: Vec::new(),
        refused_events: Vec::new(),
    };
    for step in &world.steps {
        let user = &world.users[step.user];
        let ts = step.ts.timestamp_millis();
        truth.events.push(TruthEvent {
            client_id: step.client_id,
            user: user.session,
            ts,
        });
        if !user.consent {
            truth.refused_events.push(step.client_id);
        }
        if let Some(purchase) = &step.purchase {
            counts.refusing_purchases += u64::from(!user.consent);
            counts.adblock_purchases += u64::from(user.adblock);
            truth.purchases.push(TruthPurchase {
                order_id: purchase.order_id.clone(),
                user: user.session,
                ts,
                consent: user.consent,
                adblock: user.adblock,
            });
        }
    }
    truth
}

fn window_label(days: Option<u32>) -> String {
    days.map_or_else(|| "all".to_owned(), |days| format!("{days}d"))
}

const WORLD_COLUMNS: [&str; 12] = [
    "sessions",
    "groups",
    "events",
    "item_purchases",
    "generated_orders",
    "shared_device_users",
    "shared_email_users",
    "shared_phone_users",
    "reassigned_phone_users",
    "forwarded_link_users",
    "refusing_purchases",
    "adblock_purchases",
];

fn header(config: &SweepConfig, cells: &[Cell]) -> String {
    let mut columns: Vec<String> = ["cell", "seed", "arm", "purchase_unit"]
        .map(String::from)
        .to_vec();
    columns.extend(cells[0].values.keys().cloned());
    columns.extend(WORLD_COLUMNS.map(String::from));
    columns.extend(
        [
            "observed_purchases",
            "order_rows",
            "consent_identity_rows",
            "wall_seconds",
        ]
        .map(String::from),
    );
    for days in &config.windows_days {
        let label = window_label(*days);
        columns.extend(Tally::COLUMNS.iter().map(|name| format!("{name}_{label}")));
    }
    columns.join(",") + "\n"
}

#[allow(clippy::too_many_arguments)]
fn row(
    config: &SweepConfig,
    index: usize,
    cell: &Cell,
    seed: u64,
    arm: Arm,
    counts: &WorldCounts,
    arm_counts: &ArmCounts,
    wall: f64,
) -> String {
    let unit = match config.purchase_unit {
        PurchaseUnit::Item => "item",
        PurchaseUnit::Order => "order",
    };
    let mut fields: Vec<String> = vec![
        index.to_string(),
        seed.to_string(),
        arm.name().into(),
        unit.into(),
    ];
    fields.extend(cell.values.values().map(f64::to_string));
    fields.extend(
        [
            counts.sessions,
            counts.groups,
            counts.events,
            counts.item_purchases,
            counts.generated_orders,
            counts.shared_device_users,
            counts.shared_email_users,
            counts.shared_phone_users,
            counts.reassigned_phone_users,
            counts.forwarded_link_users,
            counts.refusing_purchases,
            counts.adblock_purchases,
            arm_counts.observed_purchases,
        ]
        .map(|value| value.to_string()),
    );
    fields.push(arm_counts.order_rows.to_string());
    fields.push(arm_counts.consent_identity_rows.to_string());
    fields.push(format!("{wall:.3}"));
    for tally in &arm_counts.windows {
        fields.extend(tally.values().map(|value| value.to_string()));
    }
    fields.join(",") + "\n"
}

/// Per cell, arm and window: shares of eligible purchases across seeds (mean, min, max).
fn summary(config: &SweepConfig, cells: &[Cell], results: &[(usize, Vec<ArmCounts>)]) -> String {
    let swept = config.swept();
    let mut text = format!(
        "# Replay summary\n\nSeeds: {:?}. Purchase unit: {}. Eligible and no prior are means per run. Shares are of eligible purchases, mean over seeds with [min, max]. Consent violations and ad-blocker counts are sums over seeds.\n\n",
        config.seeds,
        match config.purchase_unit {
            PurchaseUnit::Item => "ordered item",
            PurchaseUnit::Order => "generated order",
        }
    );
    text.push_str("| cell | swept | arm | window | eligible | no prior | correct | wrong | unlinked | consent violations | adblock correct/eligible |\n");
    text.push_str("|---|---|---|---|---:|---:|---|---|---|---:|---:|\n");
    for (index, cell) in cells.iter().enumerate() {
        let label: Vec<String> = swept
            .iter()
            .map(|name| format!("{name}={}", cell.values[*name]))
            .collect();
        for (position, arm) in config.arms.iter().enumerate() {
            for (window, days) in config.windows_days.iter().enumerate() {
                let tallies: Vec<&Tally> = results
                    .iter()
                    .filter(|(cell, _)| *cell == index)
                    .map(|(_, arms)| &arms[position].windows[window])
                    .collect();
                let share = |part: fn(&Tally) -> u64| {
                    let shares: Vec<f64> = tallies
                        .iter()
                        .filter(|tally| tally.eligible > 0)
                        .map(|tally| part(tally) as f64 / tally.eligible as f64)
                        .collect();
                    if shares.is_empty() {
                        return "n/a".to_owned();
                    }
                    let mean = shares.iter().sum::<f64>() / shares.len() as f64;
                    let min = shares.iter().copied().fold(f64::INFINITY, f64::min);
                    let max = shares.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    format!("{mean:.3} [{min:.3}, {max:.3}]")
                };
                let sum = |part: fn(&Tally) -> u64| tallies.iter().map(|t| part(t)).sum::<u64>();
                let runs = tallies.len().max(1) as f64;
                text.push_str(&format!(
                    "| {index} | {} | {} | {} | {:.1} | {:.1} | {} | {} | {} | {} | {}/{} |\n",
                    label.join(" "),
                    arm.name(),
                    window_label(*days),
                    sum(|t| t.eligible) as f64 / runs,
                    sum(|t| t.no_prior) as f64 / runs,
                    share(|t| t.correct),
                    share(Tally::wrong),
                    share(|t| t.unlinked),
                    sum(|t| t.consent_violation),
                    sum(|t| t.adblock_correct),
                    sum(|t| t.adblock_eligible),
                ));
            }
        }
    }
    text
}

fn read_sessions(file: File, limit: Option<u64>, send: mpsc::Sender<Session>) -> Result<u64> {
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
        if send.blocking_send(session).is_err() {
            bail!("replay stopped before the input ended");
        }
        sessions += 1;
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn replay_sample(pool: PgPool, refuse: f64) -> Result<(SweepConfig, Vec<ArmCounts>)> {
        let mut config = SweepConfig::parse(include_str!("../../../eval/replay.json"))?;
        // Every collision on, so a refusing user shares devices, emails, phones and links.
        for (name, value) in [
            ("p_refuse_consent", refuse),
            ("p_shared_device", 1.0),
            ("p_shared_email", 1.0),
            ("p_shared_phone", 1.0),
            ("p_forwarded_link", 1.0),
            ("p_login", 1.0),
            ("p_inapp", 0.5),
            ("p_adblock", 0.0),
        ] {
            let parameter = config.parameters.get_mut(name).context(name)?;
            parameter.value = value;
            parameter.sweep.clear();
        }
        let cells = config.cells();
        let tracker = TaskTracker::new();
        let cancel = CancellationToken::new();
        let runner = Runner::new(&pool, &tracker, &cancel, IdentifierHasher::new(b"test")).await?;
        let input =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/replay/sample.jsonl");
        let (counts, arms) = runner.replay(&config, &cells[0], 1, &input, None).await?;
        assert_eq!(counts.sessions, 20);
        assert!(counts.groups < 20);
        cancel.cancel();
        Ok((config, arms))
    }

    /// Refusing users, with every collision drawn, produce no stored identity and no link.
    #[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
    async fn consent_gate_holds_end_to_end(pool: PgPool) -> Result<()> {
        let (config, arms) = replay_sample(pool, 1.0).await?;
        for (arm, counts) in config.arms.iter().zip(&arms) {
            assert_eq!(counts.consent_identity_rows, 0, "{arm:?}");
            for tally in &counts.windows {
                assert_eq!(tally.consent_violation, 0, "{arm:?}");
                assert_eq!(tally.correct + tally.wrong(), 0, "{arm:?}");
                assert!(tally.eligible > 0);
            }
        }
        Ok(())
    }

    /// The same sample with consent links purchases in FPTA, and shared identifiers make
    /// some links wrong.
    #[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
    async fn consenting_users_are_linked_and_collisions_mislink(pool: PgPool) -> Result<()> {
        let (config, arms) = replay_sample(pool, 0.0).await?;
        let fpta = config
            .arms
            .iter()
            .position(|arm| *arm == Arm::Fpta)
            .context("fpta arm")?;
        let unbounded = &arms[fpta].windows[config.windows_days.len() - 1];
        assert!(unbounded.correct > 0);
        assert!(unbounded.wrong_other_user > 0);
        Ok(())
    }
}
