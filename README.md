# xtrackr

xtrackr is a first-party web analytics server written in Rust. A small script on your site sends events to xtrackr through a path on the same domain. xtrackr stores them in PostgreSQL and shows them on an owner-only dashboard.

It is also the reference implementation for a paper on first-party tracking under browser tracking prevention. The replay harness and benchmark in this repository produce the paper's measurements.

## What it does

- **Collection.** `x.js` (4.3 KB, 1.8 KB gzipped) queues calls made before it loads, sends pageviews and custom events, and gives each event a client event ID. Single-page sites get a pageview on every history change.
- **Browser ID.** The server sets an `xt_id` cookie (HttpOnly, Secure, SameSite=Lax). The script never writes a cookie or local storage. The `_xt` link parameter carries the ID to a sibling domain or from an in-app browser to the system browser.
- **Identity resolution.** When a visitor logs in or checks out, `xt('identify', {email, phone})` normalises the identifier (lower-case email without the `+alias`, E.164 phone) and stores only a keyed HMAC-SHA256 of it. No match creates a customer, one match reuses it, several matches merge into the lowest customer ID. The merge runs in one PostgreSQL transaction, and repeating it changes nothing.
- **Rehydration.** After identification, the browser's anonymous events from the previous 28 days are attached to the customer.
- **Deduplication.** Events are unique by client event ID. Orders have one row per order ID, whether they come from the script, a back-end webhook or retries. The script's report keeps the attribution fields (page, referrer, UTM). The webhook's report sets the value, currency and customer. Both are single-row `INSERT ... ON CONFLICT` writes.
- **Workspaces.** Each workspace owns its sites, members and order-webhook token. Identity resolution never crosses workspaces: the same email on two workspaces is two customers.
- **Dashboard.** Pageviews, visitors, sessions, conversions and revenue with the change against the previous period, a daily chart, an hour-by-weekday heatmap, and top pages, referrers, UTM sources and events. Settings cover sites with their install snippet, members, the webhook token and your account.
- **Sign-in.** Email and password (argon2id), with optional OpenID Connect sign-in such as Microapps ID. OIDC lives in its own crate, `crates/oidc`, and the server compiles it only with the `oidc` Cargo feature (on by default). Without the feature or the `XTRACKR_OIDC_*` settings, the server has no OIDC code path.
- **Insights module (optional).** `crates/insights`, compiled only with the `insights` Cargo feature (on by default). It adds per-event context (country, region and city from a local DB-IP Lite database, OS, device, browser, screen width, language, UTM term and content, and the IP address as the workspace allows), a query API over metrics and up to three dimensions with filters, funnels, a realtime view and a raw event list. See [docs/insights.md](docs/insights.md). The dashboard adds Explore, Realtime, Funnels and Events views when the module is present.
- **Replay harness.** `xtrackr replay` runs recorded sessions (OTTO dataset format) through the same core code without HTTP, in FPTA mode or in a plain browser-pixel baseline mode, with simulated identity loss. See [docs/replay.md](docs/replay.md).
- **Benchmark.** `xtrackr bench` measures ingest throughput, latency percentiles, CPU time and RSS. See [docs/bench.md](docs/bench.md).

## Privacy

- The core never reads the client IP address and reduces the user agent to a browser family code (Chrome, Safari, Firefox, Edge, in-app, other). A build with `--no-default-features` (the paper build) has no IP code path at all.
- With the insights module, each workspace chooses what is kept of the IP address: truncated to /24 or /48 (the default), full, or nothing. Events sent without consent never keep an IP. The address is never used for identity.
- Email and phone are stored only as keyed hashes.
- With `requireConsent: true`, the script sends events without a browser ID until `xt('consent', true)`. It does not send identifiers or link IDs without consent. `xt('consent', false)` makes the server clear the cookie.
- There is no browser fingerprinting and no fallback that guesses identity from IP or user agent.
- A daily job deletes events and orders older than `XTRACKR_RETENTION_DAYS` (default 395).

## Install on a site

Serve xtrackr under a path of your own domain. On Cloudflare Pages, a Pages Function that forwards `/x/e`, `/x/i` and `/x/x.js` is enough. Then add:

```html
<script>window.xt=window.xt||function(){(xt.q=xt.q||[]).push(arguments)};xt('init',{endpoint:'/x'})</script>
<script async src="/x/x.js"></script>
```

The script API is in [docs/snippet.md](docs/snippet.md). The HTTP protocol, including the order webhook, is in [docs/protocol.md](docs/protocol.md).

## Run

You need Rust 1.100 and PostgreSQL. Migrations are embedded and run at startup.

```sh
export XTRACKR_DATABASE_URL=postgres://user:pass@127.0.0.1:5432/xtrackr
export XTRACKR_PUBLIC_URL=https://xtrackr.example.com  # origin for the CSRF check and the OIDC callback
export XTRACKR_ID_KEY=...                     # at least 32 bytes; keys identifier hashes and the OIDC flow cookie
echo 'a long password' | cargo run --release -p xtrackr -- user add --email you@example.com --workspace 'My sites' --site example.com
cargo run --release -p xtrackr                # listens on 127.0.0.1:8790
```

Optional settings: `XTRACKR_ADDR`, `XTRACKR_SIGNUP` (`open` lets anyone create an account and workspace; default `closed`), `XTRACKR_SESSION_DAYS` (30), `XTRACKR_RETENTION_DAYS`, `XTRACKR_COOKIE_DAYS` (400), `XTRACKR_COOKIE_DOMAIN`, `XTRACKR_PHONE_CC` (default calling code), `XTRACKR_POOL` (4), `XTRACKR_QUEUE` (10000), `XTRACKR_BATCH` (500), `XTRACKR_FLUSH_MS` (200), `XTRACKR_LOG_JSON`.

OIDC sign-in: `XTRACKR_OIDC_ISSUER`, `XTRACKR_OIDC_CLIENT_ID`, `XTRACKR_OIDC_CLIENT_SECRET` and `XTRACKR_OIDC_LABEL` (button text, default "Microapps ID"). Register `<XTRACKR_PUBLIC_URL>/auth/oidc/callback` with the provider.

The dashboard is at `/dashboard/`. The API is described in [docs/api.md](docs/api.md).

## How ingest works

The `/e` handler validates a batch of up to 50 events and puts them on a bounded queue. When the queue is full it answers 503 rather than growing. One writer task drains the queue and writes up to `XTRACKR_BATCH` events per statement (a multi-row insert from `UNNEST` arrays), or a partial batch after `XTRACKR_FLUSH_MS`. On shutdown it writes what is queued before exiting.

## Development

```sh
make db        # PostgreSQL 18 in Docker on 172.17.0.1:55440
make check     # fmt, clippy, Rust tests (cargo t), snippet tests
```

`cargo t` runs each test case in its own process with a hard deadline: 2 s for unit tests, 5 s for integration tests. Integration tests use a fresh migrated database per case. The dashboard source is in `crates/xtrackr/ui` (React, Vite, Bun; `bun run mock` serves it with fixture data, sign in as dev/dev). `bun run build` writes the three files the binary embeds.

## Layout

| Path | Contents |
| --- | --- |
| `crates/core` | Components: `account` (workspaces, users, sites, sessions), `event` (model, batch insert, ingest queue), `identity`, `order`, `stats`, `retention`; migrations |
| `crates/oidc` | `oidc-login`: standalone OpenID Connect sign-in library (no xtrackr dependencies) |
| `crates/xtrackr` | Binary: HTTP server, `replay`, `bench`; the snippet in `assets/`; the dashboard in `ui/` |
| `docs` | Protocol, snippet, replay and benchmark documentation |

## Deploy

Deploys go through the Aquifer MCP server as app `xtrackr`. Build with `make release`
(Linux arm64, glibc 2.35) with Zig and `cargo-zigbuild` installed, then follow
Aquifer's `guide`. Never build on the VM.

| Setting | Value |
| --- | --- |
| Release folder | `target/aquifer-release` |
| Start file | `xtrackr` at the release root, with no arguments |
| Health endpoint | `/healthz`. The live Aquifer health path is unset and currently probes `/`. |
| Port | `8790` |
| Required secrets | `XTRACKR_DATABASE_URL`, `XTRACKR_ID_KEY` |

The configured Microapps ID and same-origin proxy integrations use
`XTRACKR_OIDC_CLIENT_SECRET` and `XTRACKR_PROXY_KEY` respectively. The geo database
stays outside the release at the path configured in `XTRACKR_GEO_DB`.

## License

[MIT](LICENSE).
