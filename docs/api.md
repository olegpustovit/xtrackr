# Dashboard and account API

JSON over HTTPS on the xtrackr host. The dashboard UI is served at `/dashboard/` (single page; any `/dashboard/*` path returns index.html).
Session cookie: `xt_session` (HttpOnly, Secure, SameSite=Lax, Path=/, 30 days). Every state-changing `/api` request must carry
`Content-Type: application/json` and, when an `Origin` header is present, it must equal the server's public origin (CSRF guard).
Errors: `{"error":"<short sentence>"}` with 400, 401 (not signed in), 403, 404 or 409.

## Public
- `GET /api/config` -> `{"signup":bool,"oidc":null|{"label":"Microapps ID","start":"/auth/oidc/start"}}`
- `POST /api/auth/signup` `{"email","password","workspace"}` -> 204 + cookie. 403 when signup is closed.
- `POST /api/auth/login` `{"email","password"}` -> 204 + cookie, or 401 `{"error":"Wrong email or password"}`. Emails are compared trimmed and lower-cased.
- `POST /api/auth/logout` -> 204, clears the cookie and ends the session.

## OIDC sign-in (only when the server is built with the `oidc` feature and XTRACKR_OIDC_* is set)
- `GET /auth/oidc/start` -> 302 to the provider; sets the short-lived `xt_oidc` flow cookie. `?link=1` links the provider account to the signed-in user instead of signing in.
- `GET /auth/oidc/callback?code&state` -> 302 to `/dashboard/` (signed in), or to `/dashboard/?error=<code>` where code is
  `not_linked` (no xtrackr account for this provider account and signup is closed), `already_linked`, `email_unverified`, `failed`.
  Matching order: the linked subject; else an existing user with the same verified email (the subject is then linked to that user); else, when signup is open and the email is verified, a new user and workspace. An unverified email never links or creates an account (`email_unverified`).

## Signed in
- `GET /api/me` -> `{"user":{"id","email","has_password"},"oidc_linked":bool,"workspaces":[{"id","name","role":"owner"|"member","sites":["example.com"],"webhook":bool}]}`
- `POST /api/me/password` `{"current":"..."|null,"new":"..."}` -> 204 (current required when the user has a password)
- `DELETE /api/me/oidc` -> 204 (403 when the user has no password)
- `POST /api/workspaces` `{"name"}` -> 201 workspace
- `POST /api/workspaces/{id}/sites` `{"host"}` -> 201 `{"host"}` (owner; 409 if the host is taken)
- `DELETE /api/workspaces/{id}/sites/{host}` -> 204 (owner; stored events stay)
- `GET /api/workspaces/{id}/members` -> `[{"user_id","email","role"}]`
- `POST /api/workspaces/{id}/members` `{"email","role"}` -> 201 member (owner; 404 if no user has that email)
- `DELETE /api/workspaces/{id}/members/{user_id}` -> 204 (owner, or yourself; never the last owner)
- `POST /api/workspaces/{id}/webhook` -> 200 `{"token":"..."}` (owner; shown once; replaces the previous token)
- `GET /api/report?site=example.com&from=2026-12-01&to=2026-12-08` (UTC dates, `to` exclusive, 1 to 400 days; the site must belong to one of the user's workspaces):

```json
{"totals":{"pageviews":0,"visitors":0,"sessions":0,"conversions":0,"revenue_cents":0},
 "previous":{"pageviews":0,"visitors":0,"sessions":0,"conversions":0,"revenue_cents":0},
 "days":[{"day":"2026-12-01","pageviews":0,"visitors":0,"sessions":0,"conversions":0}],
 "hours":[[0,0,"... 24 values: pageviews per UTC hour"],"... 7 rows, Monday first"],
 "pages":[{"key":"/","count":0}],"referrers":[],"utm_sources":[],"events":[]}
```
`previous` covers the same number of days immediately before `from`.

## Order webhook (per workspace)
`POST /webhook/order` with `Authorization: Bearer <workspace webhook token>`; body as in protocol.md. The site must belong to that workspace.

## CLI
`xtrackr user add --email you@example.com --workspace "Name" [--site example.com]` reads the password from stdin and creates the user, a workspace they own and optionally a site. For bootstrapping when signup is closed.
