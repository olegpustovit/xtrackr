# Collection protocol (contract between snippet and server)

All paths are relative to the endpoint the snippet is configured with (e.g. `/x` on the site, which the site proxies to the xtrackr server).

## POST /e  (events)
Body is JSON sent as `text/plain` (no CORS preflight). At most 50 events, 64 KiB.

```json
{"site":"example.com","consent":true,"link":"<uuid>|null",
 "events":[{"id":"<uuid v4, client event id>","sid":"<uuid session id>|null","t":1733580000000,
   "n":"pageview","p":"/path","r":"https://ref.example/x|''",
   "us":"utm_source","um":"utm_medium","uc":"utm_campaign",
   "o":"order id","v":1999,"c":"EUR"}]}
```
Optional keys may be omitted. `t` is ms since epoch (server clamps to now if more than 24 h off). `v` is minor units.

Server rules:
- No IP is read or stored. The User-Agent header is reduced to a browser family code.
- `consent:false`: events are stored without browser ID; an existing `xt_id` cookie is cleared.
- `consent:true`: browser ID = `xt_id` cookie, else `link`, else a new UUID v4. The server (re)sets
  `xt_id` (HttpOnly, Secure, SameSite=Lax, Path=/, Max-Age = cookie days). If both cookie and `link` exist and differ,
  the two browsers are linked to one customer (identity merge).
- Referrer is reduced to its host; a referrer equal to the site host is dropped.
- An event named `order` with `o` also records the order from source `pixel`.
- Response: `200 {"b":"<browser uuid>"|null}`. `400` for invalid input or unknown site, `503` if the ingest queue is full.

## POST /i  (identify)
`{"site":"example.com","email":"..."?,"phone":"..."?}`. Only acts when the `xt_id` cookie is present (consent given). `204`.

## POST /webhook/order  (back end)
`Authorization: Bearer <XTRACKR_WEBHOOK_TOKEN>`.
`{"site":"example.com","order_id":"A-1","value_cents":1999?,"currency":"EUR"?,"email":"..."?,"phone":"..."?,"at":"RFC3339"?}` -> `204`.

## Snippet link parameter
`_xt=<browser uuid>` on a URL carries the browser ID to a sibling domain or from an in-app browser to the system browser.
The snippet on the landing page sends it as `link` and removes it from the address bar.

## Dashboard API (owner only)
- `POST /api/login` `{"token":"..."}` -> 204 + `xt_admin` cookie (HttpOnly, Secure, SameSite=Strict), or 401.
- `POST /api/logout` -> 204, clears the cookie.
- `GET /api/sites` -> `["example.com", ...]`
- `GET /api/report?site=example.com&from=2026-12-01&to=2026-12-08` (dates UTC, `to` exclusive) -> stats::Report JSON:
  `{"totals":{"pageviews","visitors","sessions","conversions","revenue_cents"},"days":[{"day":"2026-12-01","pageviews","visitors","sessions","conversions"}],"pages":[{"key","count"}],"referrers":[...],"utm_sources":[...],"events":[...]}`
- Both GETs return 401 without a valid cookie. The UI is served at `/dashboard/`.

## Other
- `GET /x.js` serves the snippet. `GET /healthz` -> `{"sha":"<git sha>"}`.
