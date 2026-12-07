# Replay xtrackr against recorded sessions

The replay harness feeds OTTO-format sessions through the xtrackr core components (event ingest, order recording, identity resolution) and scores how each tracking arm links purchases to the purchaser's first earlier event. It draws one seeded set of losses and collisions per run and gives the same draws to every arm.

It measures what this simulation does with the parameter values in the config file. Those values are placeholders until each has a cited source. The results describe the model, not a real shop.

## Run it

Use a dedicated PostgreSQL database with no xtrackr server attached. Every run truncates `events`, `orders`, `browser_customers`, `identifiers` and `customers` in that database. A database advisory lock prevents two replays from overlapping. Example with the local dev container:

~~~sh
bash scripts/dev-db.sh
docker exec xtrackr-dev-pg psql -U xtrackr -c 'CREATE DATABASE xtrackr_replay'
cargo build --release -p xtrackr
./target/release/xtrackr replay run \
  --database-url postgres://xtrackr:xtrackr@172.17.0.1:55440/xtrackr_replay \
  --config eval/replay.json --input testdata/replay/sample.jsonl --out replay-out/sample
~~~

`--limit N` replays only the first N sessions. The output directory receives `config.json` (a copy of the config), `results.csv` and `summary.md`. The summary is also printed.

### Sampling OTTO

`replay sample` copies a deterministic subset of an OTTO file. It keeps a session when `SplitMix64(seed, session id) mod 1000000 < per-million`, in file order, and stops after `--sessions` kept lines. `--input -` reads standard input, for example from `unzip -p`.

~~~sh
./target/release/xtrackr replay sample --input otto-recsys-train.jsonl \
  --out /tmp/xt-otto-10k.jsonl --seed 20260 --per-million 10000 --sessions 10000
~~~

## Input

Each line is one OTTO session: `{"session":7,"events":[{"aid":12,"ts":1661200010000,"type":"clicks"}]}`. `type` is `clicks`, `carts` or `orders`. The harness treats each session as one true user. Events must be sorted by timestamp. `ts_unit` in the config says whether `ts` is milliseconds or seconds. Lines may be up to 8 MiB.

OTTO has no order IDs and no ad touches. An `orders` event is one ordered article (`aid`).

## Purchase unit

`purchase_unit` sets what counts as one purchase:

- `item`: every `orders` event.
- `order`: all `orders` events of one session with the same timestamp form one generated order. The harness replays it as one order event that carries the first article.

Each run reports both `item_purchases` and `generated_orders`, whichever unit is active. Every purchase gets a random order ID that the pixel and the webhook share.

## World model

The world is the simulated truth for one run. It depends only on the input, the seed and the cell's parameter values. Each draw comes from a SplitMix64 stream keyed by seed, session ID and purpose. A draw is consumed whatever the probability, so two cells with the same seed share their uniform draws.

**Groups.** Each session draws five collisions against the first session of the open group: shared device, shared email, shared phone, reassigned phone and forwarded link. If it draws at least one and the group has fewer than `max_group_size` sessions, it joins the group. Otherwise it starts a new group. Members of different groups never share a browser or an identifier, so groups replay independently, up to 16 at a time. Within a group, events of all members replay in timestamp order.

**Users.** Each user draws Safari, consent refusal, ad blocker and whether the ad blocker also blocks the first-party endpoint. Each user gets a random email and phone number. Neither contains the session ID. Shared email and shared or reassigned phone copy the group's first user's value. In this model a reassigned phone and a shared family phone cause the same identifier collision. They are separate parameters so each rate can carry its own source.

**Devices.** A user has one device with one system browser. With a shared device, the user uses the group's first user's device and its stored IDs. Safari is a property of the device.

**Visits.** A gap of at least `visit_gap_minutes` starts a visit. Each visit draws in-app, link carry and login. An in-app visit places its first event in a fresh in-app browser context and the rest in the device's system browser. With link carry, the second event's URL carries the in-app ID as `_xt`. Login happens on the first system-browser event, or on the only event of a one-event in-app visit.

**Forwarded link.** A user with this collision opens their first visit through a link that carries the group's first user's stored storefront ID.

**Purchases.** Each purchase draws a checkout on a separate domain, link carry to that domain, whether checkout captures email and phone, and the pixel's position among the webhook deliveries.

## Arms

All arms replay the same world. Each arm has its own workspace and site hosts in the database. Truth (session IDs, which user owns which event) never reaches an arm. An arm receives only events, identify calls and order reports, as the HTTP handlers would.

| Arm | Config name | Browser ID | Server identity | Orders |
| --- | --- | --- | --- | --- |
| a. Pixel only | `pixel` | Script storage per site and browser context. Safari clears it after `safari_script_storage_days` without a visit. Ignores `_xt`. | None | Pixel only. |
| b. Conventional | `conventional` | As pixel. | None | Pixel plus webhook with the same order ID, `webhook_retries` retries, one row per order (core upsert). No identifiers. |
| c. FPTA | `fpta` | Server-set cookie with lifetime `server_cookie_days`, capped at `safari_server_cookie_days` on Safari. Cookie, else `_xt` link, else new. Cookie and a different link merge the two browsers. | Login and checkout call identify with browser and identifiers. Webhook resolves the customer by identifiers. Rehydration attaches the browser's anonymous events and orders from the 28 days before identification. | As conventional, and the webhook carries email and phone. |
| d. FPTA without retroactive linking | `fpta_no_retro` | As FPTA. | As FPTA, but rehydration is off (`Identity::without_rehydration`). Only events stored after a browser is linked carry the customer. | As FPTA. |

Ad blockers block the pixel arms' events and pixel. In conventional, the webhook still records the order, without a browser. The FPTA arms use a first-party endpoint, which an ad blocker blocks only with probability `p_adblock_blocks_first_party`.

**Consent gate.** A user who refuses consent gets no ID in any arm. Their events are stored without a browser or visit ID, and the stored ID in that context is cleared, as the `/e` handler clears `xt_id`. No arm captures their email or phone at login, checkout or in the webhook.

The harness calls the core components directly, so it skips the HTTP handlers' timestamp clamp and sends input timestamps as they are.

## Parameters

`eval/replay.json` holds every loss and collision parameter. The code has no default for any of them. Each entry has `value`, `source` (citation; currently a marked placeholder) and an optional `sweep` list.

| Parameter | Unit | Meaning |
| --- | --- | --- |
| `visit_gap_minutes` | minutes | Inactivity that starts a new visit. |
| `p_safari` | per device | Device's system browser is Safari. |
| `safari_script_storage_days` | days | Script-set storage lifetime on Safari since the last visit (pixel arms). |
| `server_cookie_days` | days | Server-set cookie lifetime since the last visit (FPTA arms). |
| `safari_server_cookie_days` | days | Cap on the server-set cookie on Safari (FPTA arms). |
| `p_refuse_consent` | per user | User refuses consent. |
| `p_adblock` | per user | User runs an ad blocker. |
| `p_adblock_blocks_first_party` | per ad-blocker user | The blocker also blocks the first-party endpoint. |
| `p_inapp` | per visit | Visit starts in an in-app browser. |
| `p_inapp_link_carry` | per visit | The in-app to system-browser handoff carries `_xt` (FPTA only). |
| `p_login` | per visit | User logs in with email (FPTA identifies the browser). |
| `p_checkout_domain` | per purchase | Checkout runs on a separate domain with separate storage. |
| `p_checkout_link_carry` | per purchase | The link to the checkout domain carries `_xt` (FPTA only). |
| `p_checkout_email` | per purchase | Checkout captures the email. |
| `p_checkout_phone` | per purchase | Checkout captures the phone. |
| `webhook_retries` | count | Extra identical webhook deliveries per order (non-pixel arms). |
| `max_group_size` | count | Largest collision group. 1 disables collisions. |
| `p_shared_device` | per session | Uses the group's first user's device. |
| `p_shared_email` | per session | Uses the group's first user's email. |
| `p_shared_phone` | per session | Uses the group's first user's phone (family phone). |
| `p_reassigned_phone` | per session | Got the group's first user's phone number after reassignment. |
| `p_forwarded_link` | per session | First visit arrives through a link forwarded by the group's first user. |

Top-level settings: `purchase_unit`, `ts_unit`, `windows_days` (attribution windows; `null` is unbounded), `seeds` and `arms`.

**Sweep.** The grid is the Cartesian product of all `sweep` lists, with other parameters at `value`. Each cell runs once per seed. One run replays every listed arm on the same world.

## Oracle and scoring

For a purchase at time `t` and a window `W`, the eligible events are the purchaser's own input events with `t - W <= ts < t`. Same-timestamp events and the purchase itself are not eligible. The target is the first eligible event, with ties broken by input order. A purchase without an eligible event counts as `no_prior` and is not scored.

The server-side link for an arm: take the order row's customer if set, else its browser. The linked history is every stored event of the group with that customer (or browser) and `t - W <= ts < t`. The linked first event is the earliest of those. Each eligible purchase scores as one of:

- `correct`: the linked first event is the target.
- `wrong_other_user`: the linked first event belongs to another user.
- `wrong_first_event`: the linked first event is the purchaser's, but not the target (a truncated history).
- `unlinked`: no order row, no customer or browser on it, or no linked event in the window.
- `consent_violation`: the purchaser refused consent and the purchase has a linked first event. This replaces correct or wrong.

`wrong` is the sum of both wrong outcomes. `correct_mixed_history` counts correct purchases whose linked history also contains another user's events. The ad-blocker columns repeat the counts for purchases of ad-blocker users. `eligible` is the denominator for every share.

## Output

`results.csv` has one row per cell, seed and arm:

- `cell`, `seed`, `arm`, `purchase_unit`, then every parameter value of the cell.
- Arm-independent counts: `sessions`, `groups`, `events` (replayed), `item_purchases`, `generated_orders`, users per collision type, `refusing_purchases`, `adblock_purchases`.
- `observed_purchases`: purchases with an order row. `order_rows`: all order rows of the arm. Equal values mean the webhook and its retries created no extra rows.
- `consent_identity_rows`: events and order rows of refusing users that carry a browser or customer.
- `wall_seconds`: time for the run, all arms together, including the reset and scoring.
- Per window (`7d`, `28d`, `all`): `purchases`, `no_prior`, `eligible`, `correct`, `correct_mixed_history`, `wrong`, `wrong_other_user`, `wrong_first_event`, `unlinked`, `consent_violation`, `adblock_eligible`, `adblock_correct`, `adblock_wrong`, `adblock_unlinked`.

`summary.md` lists, per cell, arm and window, the mean eligible count, the correct, wrong and unlinked shares as mean [min, max] over seeds, the total consent violations, and ad-blocker correct over eligible.

## Limits

- One OTTO session is one user on one device. The model has no cross-device journeys beyond shared devices.
- Collisions only form between neighbouring sessions in input order.
- FPTA arms attribute by customer when the order has one. Events stored before identification and outside rehydration do not join the history, even if the order's browser matches them.
- `testdata/replay/sample.jsonl` (20 sessions) exercises the harness. Its results are a smoke test.
