# Benchmark the ingest path

Build with `cargo build --release -p xtrackr` and run on Linux. Use a dedicated test database and site.

## Core mode

```sh
./target/release/xtrackr bench --mode core --database-url "$BENCH_DATABASE_URL" \
  --events 1000000 --concurrency 4 --batch 1000 --queue 8192 --flush 50 \
  --seed 1 --out core.json
```

Core mode applies the embedded migrations and checks that all five analytics tables are empty. With `--reset` it truncates those tables and restarts their sequences before timing. Use the database exclusively for the run. The command leaves the generated rows in place and verifies the row count after timing.

Producers wait for space in the bounded ingest queue. After submitting up to `--batch` events, each producer calls `flush()` before starting its next group. Core latency runs from the first submit in a producer group through the flush acknowledgement. It includes queue backpressure, batching, and PostgreSQL writes. Concurrent producers can share actual inserts. The writer uses `--batch` as its maximum insert size and `--flush` as its partial-batch timer in milliseconds. Throughput includes all flushes.

## HTTP mode

Start the real server separately with the benchmark site configured, then run:

```sh
./target/release/xtrackr bench --mode http --url http://127.0.0.1:8080 \
  --site example.com --events 100000 --concurrency 4 --per-request 50 \
  --server-pid "$SERVER_PID" --database-url "$BENCH_DATABASE_URL" --out http.json
```

Each worker opens one TCP connection before timing and sends sequential HTTP/1.1 requests to `POST /e` over keep-alive. The client accepts direct plain HTTP origins and expects a Content-Length response. Each request carries up to 50 events and the final request may carry fewer. Use a fresh database or a different seed for each run to avoid server-side deduplication. An HTTP error such as queue saturation (503) aborts the run. HTTP throughput counts events acknowledged by the server. Request latency measures from socket write through the complete response, excluding JSON encoding. Pending server-side flushes can finish after measurement.

`--server-pid` enables local server process accounting. The optional HTTP `--database-url` reads PostgreSQL's version outside the measurement. Point it at the server's database for accurate metadata.

## Reading the report

- `events_per_second` divides the requested event count by the measured wall time. HTTP throughput includes request construction. Workers are capped at the number of events (core) or requests (HTTP).
- `latency_ms` gives nearest-rank p50, p95 and p99 and the sample count. Each flush group or HTTP request contributes one sample, regardless of its event count.
- `process` and optional `server_process` contain cumulative user and system CPU time and current and high-water RSS before and after the run. Run CPU values are differences in seconds. RSS is in bytes and the high-water mark covers the process lifetime. The core process counters exclude PostgreSQL.
- `machine` describes the benchmark client machine. `cores` is available logical parallelism. `versions` records PostgreSQL and the benchmark binary's build SHA when available.
- `command` records argv in order with the database URL redacted. The same seed and event index always produce the same event ID. The event timestamp comes from the start of each run so that the server accepts it as current.

JSON goes to stdout and, when supplied, to `--out`. Run `xtrackr bench --help` for the option list.
