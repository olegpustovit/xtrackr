# Insights module (GA-style analytics)

Optional. Lives in `crates/insights` (crate `xtrackr-insights`) and is compiled into the server only with the
`insights` Cargo feature (default on). The paper's core (`crates/core`) never depends on it, never sees IP addresses,
and `cargo build -p xtrackr --no-default-features` produces the paper build without it.

## Capture (hot path)
For each accepted event the server builds one `capture::Context` from the request and the event, and submits it to
`capture::Writer` (a bounded queue + one batching writer, same pattern as core Ingest; rows go to `event_context`
with one multi-row INSERT ... ON CONFLICT (client_id) DO NOTHING). Building a Context does not allocate: fixed-size
fields, borrowed input, small inline strings ([u8; N] + len) for country/region/city/language/utm.

Inputs:
- Client IP: from `x-xtrackr-client-ip` when `x-xtrackr-proxy-key` equals XTRACKR_PROXY_KEY (constant time; the site's
  same-origin proxy sends both), else from `cf-connecting-ip` (direct requests through Cloudflare). Never from the socket
  address. shortcut: cf-connecting-ip is trusted as given; upgrade by restricting the origin to Cloudflare IP ranges.
- IP storage per workspace (`insights_settings.ip_mode`, default 1 = truncated /24 or /48; 2 = full; 0 = off).
  When the event batch has consent:false, the IP is never stored (geo is still derived, then the IP is dropped).
- Geo: `geo::Geo` over a MaxMind-format city database (DB-IP "IP to City Lite", CC BY 4.0, attribution shown in the UI),
  memory-mapped, path from XTRACKR_GEO_DB; missing file = no geo. Lookup decodes borrowed strings (English names).
- User agent -> `ua::{Os, Device, Browser}` codes + browser major version, by substring checks, no regex, no allocation.
- Accept-Language -> primary language tag (first, lower-case, 2-3 letters).
- From the snippet (optional event fields): `sw` screen width (int), `ut` utm_term, `ux` utm_content.

## Query engine
`POST /api/insights/query` (signed in; the site must be in one of the user's workspaces):
```json
{"site":"example.com","from":"2026-12-01T00:00:00Z","to":"2026-12-08T00:00:00Z",
 "metrics":["visitors","pageviews"],
 "dimensions":["country","page"],
 "filters":[{"dim":"device","op":"eq","value":"mobile"},{"dim":"page","op":"contains","value":"/blog"}],
 "granularity":null,
 "sort":{"by":"visitors","desc":true},"limit":100,"offset":0}
```
- metrics: visitors, pageviews, sessions, events, bounce_rate (fraction 0..1, 4 decimals; a bounce is a session with at most
  one pageview), avg_session_seconds (first to last event, 1 decimal), pages_per_session (2 decimals), conversions (events
  named "order"), revenue_cents (their value_cents).
- dimensions (0 to 3): page, entry_page, exit_page, referrer, utm_source, utm_medium, utm_campaign, utm_term, utm_content,
  country, region, city, os, device, browser, browser_version, screen (buckets: <576, 576-767, 768-991, 992-1199, 1200+),
  language, event, hour (0-23 UTC), weekday (1-7, Monday=1), ip (only when the workspace stores IPs).
- granularity: null | "hour" | "day" | "week" | "month" adds a leading "time" dimension.
- filters: op in eq, neq, contains, not_contains, in (value array or comma-separated string), gt, lt (numeric dims:
  hour, weekday); all ANDed, at most 20. Values compare as text; a missing value compares as ""; contains is case-insensitive.
- sort: any column of the query; default time ascending with a granularity, else the first metric descending. Ties go by
  the dimensions, ascending; nulls last. limit defaults to 100.
- Session metrics (sessions, bounce_rate, avg_session_seconds, pages_per_session) are computed per session_id; when
  combined with event-level dimensions the session takes the dimension values of its first event (GA's session scope).
  A session is what of it falls in [from, to); filters pick sessions by their first event and do not trim the session.
  entry_page and exit_page are the first and last path of the event's session.
- country, region, city, os, device, browser, browser_version ("Chrome 131"), screen, language, utm_term, utm_content and
  ip come from event_context (LEFT JOIN on client_id; events without one have null there). ip is the stored address only:
  null when the workspace stores none or the batch had no consent.
- SQL is generated from whitelisted fragments only (column names from enums, values always bound) and runs as one
  statement in a transaction with SET LOCAL statement_timeout = '5s'. Hard limits: range <= 400 days, limit <= 10000,
  <= 3 dimensions. Invalid input and a query over the timeout answer 400 {"error": "..."}.
- Response (columnar, cheap to render in the grid):
```json
{"columns":[{"name":"country","kind":"dimension","type":"string"},{"name":"visitors","kind":"metric","type":"int"}],
 "rows":[["DE",120],["US",80]],"total_rows":42,"totals":[null,200],"elapsed_ms":12}
```
- `POST /api/insights/query.csv` same body, returns text/csv of all rows (limit defaults to and is at most 100000). Text
  cells starting with = + - @ get a leading ' so spreadsheets do not evaluate them.
- Measured (1M synthetic events, 30-day range = 500k rows, dev Postgres 18 in Docker, default work_mem): 3 dimensions
  with context (country, device, page; visitors, pageviews) p50 490 ms; with session metrics and entry_page 770 ms;
  event-only dimensions 290 ms; funnel 70 ms; event page 1-17 ms; realtime 15 ms.

## Other endpoints
- `GET /api/insights/realtime?site=` -> `{"visitors_5m":n,"visitors_30m":n,"pageviews_30m":n,"minutes":[{"t":"...","pageviews":n}x30],"pages":[{"key","count"}],"countries":[...],"referrers":[...],"recent":[{"id","ts","name","path","referrer","country","city"}]}`
  over the current UTC minute and the 29 before it; top lists (10) count visitors; recent is the last 50 events, newest first.
- `POST /api/insights/funnel` `{"site","from","to","steps":[{"kind":"page"|"event","op":"eq"|"contains","value":"/pricing"}...] (2-8),"window":null|seconds}`
  -> `{"steps":[{"label":"Page is /pricing","sessions","conversion":0.42,"dropoff":n}]}`. op defaults to eq; contains is
  case-sensitive. window null: a session counts for step k when it reached steps 1..k in order. window set: the same per
  visitor (browser_id), with every later step within window seconds of their first step 1; "sessions" then counts visitors.
- `GET /api/insights/events?site=&from=&to=&before=<event id>&limit=200&f=dim:op:value...` -> raw event grid (keyset
  pagination by (ts, id), newest first; limit 1-5000; filters as in the query engine, repeated `f`, `in` values comma-separated,
  no entry_page/exit_page):
  `{"columns":[{"name","type"}...],"rows":[[id,ts,name,path,referrer,browser_id,session_id,customer_id,ip,country,region,city,os,device,browser,screen_w,language]...],"next":"<id>|null"}`
- `GET /api/workspaces/{id}/insights` -> `{"ip_mode":"full"|"truncated"|"off"}`; `PUT` same body (owner).
- `GET /api/insights/meta` -> `{"metrics":[{"name","label","type":"int"|"float"}],"dimensions":[{"name","label","type":"string"|"int"}],"operators":[{"name","label"}]}`, for the UI.

## Retention
The daily retention job also deletes `event_context` rows older than the retention window.
