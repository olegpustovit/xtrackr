# Replay xtrackr against recorded sessions

Use a dedicated PostgreSQL database with the server stopped. The harness applies core migrations and refuses a database with rows in the event, order, or identity tables unless you pass `--reset`. Reset truncates those five tables and resets their sequences without cascading. Replay reuses its workspace and site registrations on repeat runs. A database advisory lock prevents overlapping replay runs. A failed replay can leave partial writes.

From the repository root, set `REPLAY_DATABASE_URL` to the URL of that dedicated database and run both modes on the same input and seed.

~~~sh
mkdir -p replay-out
for mode in fpta baseline; do
  cargo run --release -p xtrackr -- replay --database-url "$REPLAY_DATABASE_URL" \
    --input testdata/replay/sample.jsonl --out "replay-out/$mode.json" \
    --mode "$mode" --reset --seed 42 --limit 20 --ts-unit ms \
    --p-safari 0.25 --p-refuse 0.05 --p-inapp 0.10 --p-login 0.10 \
    --p-xdomain 0.20 --p-link-carry 0.90 --webhook 3 || exit
done
~~~

For an OTTO run, use the uncompressed `train.jsonl` or `test.jsonl`. Set `--limit` to replay a prefix, or omit it to replay the entire file. Record the input checksum, xtrackr revision, PostgreSQL version, and machine when comparing results. The harness sends data directly through the core components and preserves the input timestamps.

## Input

Each UTF-8 line is one [OTTO session](https://github.com/otto-de/recsys-dataset#data-format). The harness treats each unique integer `session` as one ground-truth user. OTTO's README examples use Unix milliseconds, the default. Use `--ts-unit s` for integer Unix seconds. Events must be sorted by timestamp, with ties kept in input order. The maximum line size is 8 MiB.

~~~json
{"session":7,"events":[{"aid":12,"ts":1661200010000,"type":"clicks"},{"aid":12,"ts":1661200020000,"type":"carts"},{"aid":12,"ts":1661200030000,"type":"orders"}]}
~~~

To adapt another dataset, group events by a stable ground-truth user key, map each key to a unique integer `session` and each product to an integer `aid`, normalize timestamps to one unit, and stable-sort each user's events. Map product views to `clicks`, cart additions to `carts`, and distinct purchases to `orders`. Emit one JSONL record per user. Each order event is one true order, including events with identical timestamps. If the source stores multiple item rows per purchase, collapse those rows to one order event before export. OTTO has article-level order events, so the OTTO denominator counts those records. The simulated user represents an OTTO session within its observation window.

## Simulation

A per-user SplitMix64 stream draws browser family, consent, in-app visits, logins, and checkout domains. Separate streams generate client IDs and choose report order, keeping the paired modes on the same input events and random conditions. Visits split at gaps of at least 30 minutes. A handoff places the first event in-app and subsequent events in the system browser. A one-event in-app visit has no observed system-browser event.

| Option | Default | Effect |
| --- | ---: | --- |
| `--mode` | `fpta` | Server-set cookie, link carry, and core identity resolution at login and checkout. Baseline uses script-set browser storage only. |
| `--seed` | 0 | Run seed, combined with the user key. |
| `--p-safari` | 0.25 | Safari probability per user. This is a placeholder for sensitivity analysis. Baseline Safari loses its system-browser ID after seven days of inactivity. In this model, the FPTA cookie survives the observed interval. |
| `--p-refuse` | 0.05 | Consent refusal per user. Neither mode assigns that user browser or visit IDs. FPTA can still resolve the synthetic checkout email without a browser. |
| `--p-inapp` | 0.10 | In-app handoff probability per visit. |
| `--p-login` | 0.10 | Login probability per visit. FPTA identifies the consenting browser on the system-browser portion, or the sole event of a one-event visit. |
| `--p-xdomain` | 0.20 | Cross-domain probability per order. Baseline gets a fresh isolated checkout ID when consent is present. FPTA carries the current browser ID. |
| `--p-link-carry` | 0.90 | Link carry probability for FPTA in-app handoffs. |
| `--webhook N` | omitted | Each order has a pixel report. With the flag, add a webhook and N identical webhook retries. Place the pixel at a seeded pseudo-random position among those deliveries. |

The harness registers the storefront and checkout domains in one replay workspace. Cross-domain checkout events use the checkout site and model independent browser storage. Order reports use the storefront as their canonical site key so pixel and webhook deliveries deduplicate against the same order. Event names are `pageview`, `cart`, and `order`. Synthetic checkout and login emails have the form `user<id>@example.test`. Core rehydration uses its configured lookback on recorded event times.

## Results

The JSON records the effective settings and seed. The database URL is omitted to keep credentials out of the results. Input is streamed with bounded process memory. Ground truth lives in PostgreSQL temporary tables on a dedicated connection and is discarded when that connection closes.

- **RQ1 first touch** counts true orders whose canonical order row and user's first input event have the same non-null stored customer in FPTA or stored browser in baseline. The denominator is all true orders, including drops.
- **RQ1 event share** measures the fraction of each ordering user's input events attributed to each order's identity. It averages over that user's orders, then gives each ordering user equal weight. Missing orders and anonymous attribution contribute zero. Wrong merges count customer IDs associated with more than one true user via browser mappings, events, or orders.
- **RQ2 deduplication** compares canonical order rows to the ground-truth order keys and counts missing keys, excess rows for known keys, and rows with unexpected keys. Webhook retry reports are expected and do not count as duplicate order rows. The JSON also includes true and persisted event counts.
- **Throughput** divides input events by wall-clock time from input open through the database metrics. It includes connection setup, any reset, ground-truth writes, and order retries. JSON writing happens after timing. This measures the replay workload with its instrumentation.

Shares with an empty denominator are reported as JSON null. The synthetic fixture exercises the harness. Treat its results as a smoke test.
