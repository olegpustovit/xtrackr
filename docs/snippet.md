# Browser snippet

`GET /x.js` serves `crates/xtrackr/assets/x.js`: hand-written ES2017, no dependencies, no build step,
about 4.4 KB raw and 1.9 KB gzipped (budget: 2 KB). It implements the client side of [protocol.md](protocol.md).

## Install

Proxy `/x` on your site to the xtrackr server (first-party requests), then put this in `<head>`:

```html
<script>window.xt=window.xt||function(){(xt.q=xt.q||[]).push(arguments)};xt('init',{endpoint:'/x'})</script>
<script async src="/x/x.js"></script>
```

The first tag queues calls until the snippet loads; the snippet then replays them in order.
It loads async, never blocks the page and never throws to it. Calls before `init` other than `consent` are dropped.

## API

| Call | Effect |
|------|--------|
| `xt('init', {endpoint, site, requireConsent, linkDomains})` | Configures and sends a pageview. Defaults: `site = location.hostname`, `requireConsent = false`, `linkDomains = []`. Only the first `init` counts. |
| `xt('consent', true \| false)` | Sets consent for this page. Not stored: call it on every page (e.g. from your consent banner). |
| `xt('event', name, {value, currency}?)` | Custom event. `value` is in minor units (cents). |
| `xt('order', {id, value, currency})` | Event named `order` with `o`, `v`, `c`; the server records the order from source `pixel`. |
| `xt('identify', {email, phone})` | Posts to `/i`. Ignored without consent. |
| `xt.link(url)` | Returns `url` with `_xt=<browser id>` when consent is given and the ID is known (after the first response), else `url` unchanged. Only defined once the snippet has loaded. |

## Behaviour

- Each event gets a client event ID (`crypto.randomUUID`, or `crypto.getRandomValues` where that is missing).
- Session ID lives in `sessionStorage` (key `xt_s`) and is renewed after 30 minutes idle.
  The snippet writes no cookie and no `localStorage`; the `xt_id` cookie is HttpOnly and set by the server.
  The browser ID returned as `b` is kept in memory only.
- `utm_source`, `utm_medium`, `utm_campaign`, `utm_term`, `utm_content` are read from the landing URL and sent
  (as `us`, `um`, `uc`, `ut`, `ux`) with every event of that page load. Every event also carries `sw`, the screen
  width in CSS pixels (`screen.width`). `ut`, `ux` and `sw` are used only by the optional insights module.
  Paths are sent without the query string. The referrer is sent with the first pageview only.
- Single-page sites: a pageview is sent on `history.pushState`, `replaceState` and `popstate` when the path changes.
- `_xt` on the landing URL is removed from the address bar with `history.replaceState`. If it is a UUID, it is sent
  as `link` on the first request that has consent, once.
- Clicks (and middle clicks) on links to a host in `linkDomains` or a subdomain of one get `_xt` added, via `xt.link`.
- Each call is one `POST {endpoint}/e` with a `text/plain` JSON body, `keepalive: true`, `credentials: 'include'`.
  Failed requests are dropped silently; there is no retry.

## Consent

With `requireConsent: true` and no `xt('consent', true)`, events are still sent with `consent: false` (cookieless
counting: the server stores them without a browser ID). `identify` is not sent, `link` is not sent and `xt.link` and
link decoration leave URLs unchanged. `xt('consent', false)` does the same even when consent is not required.

## Test

```sh
node --test crates/xtrackr/assets/x.test.mjs
```

Uses Node's built-in test runner and a hand-made fake `window`/`document`/`fetch` run through `vm`; no npm packages.
