# December 7, 2026 local example

These are local debug runs on WSL2. The workloads use synthetic orders and 1,000 synthetic events per repetition. They were run to check the commands and reports before any paper evaluation.

- RQ2 returned one canonical row with all expected fields and delivery metadata in each of 58 cases. [Order scenario table](orders.md)
- RQ3 core committed 1,000 rows in each of five repetitions. [Markdown summary](core.json.md) · [JSON](core.json)
- RQ3 HTTP committed 1,000 rows in each of five repetitions. [Markdown summary](http.json.md) · [JSON](http.json)

## Commands

The development database URL came from the adjacent dev worktree's `.env`. The PostgreSQL benchmark container was started with `docker run -d --name xtrackr-bench-pg -e POSTGRES_USER=xtrackr -e POSTGRES_PASSWORD=xtrackr -e POSTGRES_DB=xtrackr_bench -p 172.17.0.1:55441:5432 postgres:18`. This run reused that container and reset only its benchmark tables before the core repetitions.

```sh
cargo build -p xtrackr
set -a
. ../dev/.env
set +a
export BENCH_DATABASE_URL=postgres://xtrackr:xtrackr@172.17.0.1:55441/xtrackr_bench
example=docs/bench-results/2026-12-07-local
/usr/bin/time -p target/debug/xtrackr bench orders --database-url "$DATABASE_URL" > "$example/orders.md"
/usr/bin/time -p target/debug/xtrackr bench --mode core --reset --database-url "$BENCH_DATABASE_URL" --postgres-container xtrackr-bench-pg --events 1000 --concurrency 2 --batch 100 --queue 256 --flush 10 --seed 1 --out "$example/core.json" > target/bench-core-stdout.json
XTRACKR_DATABASE_URL="$BENCH_DATABASE_URL" XTRACKR_PUBLIC_URL=http://127.0.0.1:18790 XTRACKR_ADDR=127.0.0.1:18790 XTRACKR_ID_KEY=local-benchmark-only-0123456789abcdef XTRACKR_FLUSH_MS=10 target/debug/xtrackr serve > target/bench-http-server.log 2>&1 &
SERVER_PID=$!
trap 'kill "$SERVER_PID" 2>/dev/null || true' EXIT
until curl --fail --silent http://127.0.0.1:18790/healthz >/dev/null; do kill -0 "$SERVER_PID" || exit 1; sleep 0.1; done
/usr/bin/time -p target/debug/xtrackr bench --mode http --url http://127.0.0.1:18790 --server-pid "$SERVER_PID" --database-url "$BENCH_DATABASE_URL" --postgres-container xtrackr-bench-pg --events 1000 --concurrency 2 --per-request 50 --seed 11 --out "$example/http.json" > target/bench-http-stdout.json
kill "$SERVER_PID"
wait "$SERVER_PID"
trap - EXIT
```
