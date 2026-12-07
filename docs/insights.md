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
- IP storage per workspace (`insights_settings.ip_mode`, default 2 = full; 1 = truncated /24 or /48; 0 = off).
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
- metrics: visitors, pageviews, sessions, events, bounce_rate, avg_session_seconds, pages_per_session, conversions (events named "order"), revenue_cents.
- dimensions (0 to 3): page, entry_page, exit_page, referrer, utm_source, utm_medium, utm_campaign, utm_term, utm_content,
  country, region, city, os, device, browser, browser_version, screen (buckets: <576, 576-767, 768-991, 992-1199, 1200+),
  language, event, hour (0-23 UTC), weekday (1-7, Monday=1), ip (only when the workspace stores IPs).
- granularity: null | "hour" | "day" | "week" | "month" adds a leading "time" dimension.
- filters: op in eq, neq, contains, not_contains, in (value array), gt, lt (numeric dims); all ANDed.
- Session metrics (sessions, bounce_rate, avg_session_seconds, pages_per_session) are computed per session_id; when
  combined with event-level dimensions the session takes the dimension values of its first event (GA's session scope).
- SQL is generated from whitelisted fragments only (column names from enums, values always bound). Hard limits:
  range <= 400 days, limit <= 10000, statement_timeout 5 s.
- Response (columnar, cheap to render in the grid):
```json
{"columns":[{"name":"country","kind":"dimension","type":"string"},{"name":"visitors","kind":"metric","type":"int"}],
 "rows":[["DE",120],["US",80]],"total_rows":42,"totals":[null,200],"elapsed_ms":12}
```
- `POST /api/insights/query.csv` same body, returns text/csv of all rows (limit up to 100000).

## Other endpoints
- `GET /api/insights/realtime?site=` -> `{"visitors_5m":n,"pageviews_30m":n,"minutes":[{"t":"...","pageviews":n}x30],"pages":[{"key","count"}],"countries":[...],"referrers":[...]}`
- `POST /api/insights/funnel` `{"site","from","to","steps":[{"kind":"page"|"event","value":"/pricing"}...] (2-8)}`
  -> `{"steps":[{"label","sessions","conversion":0.42,"dropoff":n}]}`; a session counts for step k when it reached steps 1..k in order.
- `GET /api/insights/events?site=&from=&to=&before=<event id>&limit=200` -> raw event grid (keyset pagination, newest first):
  `{"columns":[...],"rows":[[id,ts,name,path,referrer,browser_id,session_id,customer_id,ip,country,city,os,device,browser,screen_w,language]...],"next":"<id>|null"}`
- `GET /api/workspaces/{id}/insights` -> `{"ip_mode":"full"|"truncated"|"off"}`; `PUT` same body (owner).
- `GET /api/insights/meta` -> available metrics, dimensions (with labels and value types) and operators, for the UI.

## Retention
The daily retention job also deletes `event_context` rows older than the retention window.
