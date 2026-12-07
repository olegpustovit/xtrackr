# Local order scenarios and ingest benchmarks

Run these commands from the workspace root on Linux. They use the debug binary for small examples. For a release build, use `cargo build --release -p xtrackr` and `target/release/xtrackr`.

## RQ2 order merging

Set `DATABASE_URL` from your local dev `.env`. The URL must name the local `xtrackr` or `xtrackr_bench` database.

```sh
cargo build -p xtrackr
set -a
. ./.env
set +a
target/debug/xtrackr bench orders --database-url "$DATABASE_URL"
cargo t -p xtrackr all_order_scenarios
```

The command writes synthetic reports through the canonical order writer in PostgreSQL. It prints one row per scenario and exits with an error if any check fails. `P` means pixel and `W` means webhook. The 52 sequences include both sources and zero to three interchangeable retries. Two more cases release concurrent writers from one barrier. The lost acknowledgement cases model a committed first write followed by redelivery of the same report. The two missing-source cases send just one report. The command deletes its fixture rows under a randomly generated site when it finishes.

Attribution checks browser ID, path, referrer, and all three UTM fields against the pixel, or expects nulls when the pixel is missing. Order fields check customer ID, amount in minor units, and currency against the webhook. Without a webhook, the expected values are the pixel amount and currency with a null customer ID. Delivery metadata checks source membership, report count, and first and last report timestamps. Every case expects one canonical row. The cases exercise the database merge with reports shaped like the handlers' output. They simulate acknowledgement loss at that boundary.

## RQ3 dedicated database

The dev test container disables WAL durability settings for tests. Start a separate local container for RQ3 and wait until it is ready.

```sh
docker run -d --name xtrackr-bench-pg -e POSTGRES_USER=xtrackr -e POSTGRES_PASSWORD=xtrackr -e POSTGRES_DB=xtrackr_bench -p 172.17.0.1:55441:5432 postgres:18
docker exec xtrackr-bench-pg pg_isready -U xtrackr -d xtrackr_bench
export BENCH_DATABASE_URL=postgres://xtrackr:xtrackr@172.17.0.1:55441/xtrackr_bench
mkdir -p target/bench-example
target/debug/xtrackr bench --mode core --database-url "$BENCH_DATABASE_URL" --postgres-container xtrackr-bench-pg --events 1000 --concurrency 2 --batch 100 --queue 256 --flush 10 --seed 1 --out target/bench-example/core.json
```

Core mode applies migrations, registers the benchmark site, and checks that the analytics tables are empty before the first repetition. On a reused benchmark database, pass `--reset` to truncate events, orders, browser links, identifiers, and customers and restart their sequences once before timing. The five repetitions use consecutive seeds and leave their rows in the database. All repeats use the same binary and database server. Data and caches can accumulate between repetitions. Use the database exclusively for the benchmark and keep its settings fixed.

### HTTP mode

Run the core command once first to create the schema and the default `example.com` site. Run both the HTTP server and benchmark on the same host and point both at the same database URL and role. Use the supplied container name for the PostgreSQL instance behind that URL.

```sh
XTRACKR_DATABASE_URL="$BENCH_DATABASE_URL" XTRACKR_PUBLIC_URL=http://127.0.0.1:18790 XTRACKR_ADDR=127.0.0.1:18790 XTRACKR_ID_KEY=local-benchmark-only-0123456789abcdef XTRACKR_FLUSH_MS=10 target/debug/xtrackr serve &
SERVER_PID=$!
trap 'kill "$SERVER_PID" 2>/dev/null || true' EXIT
until curl --fail --silent http://127.0.0.1:18790/healthz >/dev/null; do kill -0 "$SERVER_PID" || exit 1; sleep 0.1; done
target/debug/xtrackr bench --mode http --url http://127.0.0.1:18790 --server-pid "$SERVER_PID" --database-url "$BENCH_DATABASE_URL" --postgres-container xtrackr-bench-pg --events 1000 --concurrency 2 --per-request 50 --seed 11 --out target/bench-example/http.json
kill "$SERVER_PID"
wait "$SERVER_PID"
trap - EXIT
```

Use a fresh seed range for each HTTP invocation. Each worker opens a loopback connection before timing and uses HTTP/1.1 keep-alive to send batches to `POST /e`. Any non-200 response aborts the run. The server process must stay up for all five repetitions.

### Metrics and output

- **Committed events.** A separate PostgreSQL read counts rows for the configured site in the exact UUID range assigned to each repetition. The count must be zero before the run and match the requested number afterward. Failed writes, duplicates, and HTTP acknowledgements without a committed row cannot increase the count. The command refuses to report durable rates unless `SHOW fsync` and `SHOW full_page_writes` return `on` and `SHOW synchronous_commit` enables synchronous local commit. It also records `SHOW wal_sync_method` and `SHOW server_version` from PostgreSQL. The benchmark does not test recovery after a crash.
- **Elapsed seconds and committed events/s.** Each rate divides committed rows by wall-clock seconds. Core times producer startup through all flush acknowledgements and checks the count outside that interval. HTTP times worker startup through request completion and observation of all committed rows. It polls every 5 ms after responses and fails if rows are still missing after 30 seconds. HTTP elapsed time includes the final observation query and any polling delay. Setup, Docker memory sampling and report writing are outside the throughput interval.
- **Latency.** Each core sample runs from the first submit in a producer group of up to `--batch` events through its flush acknowledgement. It includes queue backpressure and database writes. Each HTTP sample measures socket write through the complete response, excluding JSON encoding and the final commit check. One group or request gives one sample. p50, p95 and p99 use the nearest rank, in milliseconds. Each aggregate mean and min–max range uses the five per-run values, including for percentiles.
- **xtrackr memory and CPU.** The core process, or the PID supplied in HTTP mode, reports current RSS and the lifetime RSS high-water mark in bytes. User and system CPU time are cumulative seconds, and the run totals are differences between samples. These snapshots bracket the timed operation. The high-water mark can include earlier repetitions.
- **PostgreSQL memory.** `docker stats --no-stream --format '{{.MemUsage}}' xtrackr-bench-pg` samples container memory before and after each run. The report preserves Docker's usage and limit string, including units. This is container-level accounting and includes PostgreSQL's auxiliary processes. Values are snapshots.
- **Host and version.** `machine` gives CPU model, available logical cores, host RAM from `/proc/meminfo`, and kernel release. `loadavg` records the full `/proc/loadavg` line before and after each repetition. The report includes the benchmark binary's build SHA and argv with the database URL redacted.

JSON goes to stdout and to `--out` when supplied. With `--out FILE`, the Markdown summary goes to `FILE.md`. Otherwise the summary goes to stderr. See [the local example](bench-results/2026-12-07-local/README.md).
