# Replay xtrackr against recorded sessions

The replay harness feeds OTTO-format sessions through the xtrackr core components (event ingest, order recording, identity resolution) and scores how each tracking arm links purchases to the purchaser's first earlier event. It draws one seeded set of losses and collisions per run and gives the same draws to every arm.

It measures what this simulation does with the parameter values in the config file. Those values are placeholders until each has a cited source. The results describe the model, not a real shop.

## Run it

Use a dedicated PostgreSQL database with no xtrackr server attached. Every run truncates `events`, `orders`, `browser_customers`, `identifiers` and `customers` in that database. A database advisory lock prevents two replays from overlapping. Example with the local dev container:

~~~sh
bash scripts/dev-db.sh
docker exec xtrackr-dev-pg psql -U xtrackr -c 'CREATE DATABASE xtrackr_replay'
cargo build -p xtrackr --release --no-default-features
./target/release/xtrackr replay run \
  --database-url postgres://xtrackr:xtrackr@172.17.0.1:55440/xtrackr_replay \
  --config eval/replay.json --input testdata/replay/sample.jsonl --out replay-out/sample
~~~

`--limit N` replays only the first N sessions. The output directory receives `config.json` (a copy of the config), `results.csv`, `summary.md` and `paired.jsonl`. The summary is also printed.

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

The checked-in config scores generated orders with seeds 1 through 5. Each run reports both `item_purchases` and `generated_orders`, whichever unit is active. Every purchase gets a random order ID that the pixel and the webhook share.

## World model

The world is the simulated truth for one run. It depends only on the input, the seed and the cell's parameter values. Each draw comes from a SplitMix64 stream keyed by seed, session ID and purpose. A draw is consumed whatever the probability, so two cells with the same seed share their uniform draws.

**Groups.** Each session draws five collisions against the first session of the open group: shared device, shared email, shared phone, reassigned phone and forwarded link. If it draws at least one and the group has fewer than `max_group_size` sessions, it joins the group. Otherwise it starts a new group. Members of different groups never share a browser or an identifier, so groups replay independently, up to 16 at a time. Within a group, events of all members replay in timestamp order.

**Users.** Each user draws Safari, affirmative consent, ad blocker and whether the ad blocker also blocks the first-party endpoint. Each user gets a random email and phone number. Neither contains the session ID. Shared email and shared or reassigned phone copy the group's first user's value. In this model a reassigned phone and a shared family phone cause the same identifier collision. They are separate parameters so each rate can carry its own source.

**Devices.** A shared-device collision uses the first group member's original system browser. A purchasing row is switchable if it has a purchase visit after an earlier visit in the unbounded primary window. Each switchable row has one seeded Bernoulli assignment from a separate stream. An assigned row switches permanently at the start of its first qualifying purchase visit. The second system browser has fresh storage and its own seeded Safari draw. In-app arrivals still use their own contexts. The switch carries no ID. Earlier-device events can join the order through identity resolution when the devices identify with a common login or checkout identifier.

**Visits.** A gap of at least `visit_gap_minutes` starts a visit. Each visit draws in-app, link carry and login. An in-app visit places its first event in a fresh in-app browser context and the rest in the device's system browser. With link carry, the second event's URL carries the in-app ID as `_xt`. Login happens on the first system-browser event, or on the only event of a one-event in-app visit.

**Handoff tokens.** FPTA captures the in-app storefront ID immediately after recording the source event. A forwarded link captures the first group member's ID at their first visible, consenting storefront event in their original system browser. A recipient who arrives before emission receives no token. Checkout captures a same-context storefront ID at navigation time only while the source cookie is live, using the source Safari cap. A captured token keeps its ID if the source jar later expires or rotates it. A checkout navigation replaces the other handoff on that event.

**Purchases.** Each purchase draws a checkout on a separate domain, link carry to that domain, whether checkout captures email and phone, and the pixel's position among the webhook deliveries.

## Arms

All arms replay the same world. Each arm has its own workspace and site hosts in the database. Truth (session IDs, which user owns which event) never reaches an arm. An arm receives only events, identify calls and order reports, as the HTTP handlers would.

| Arm | Config name | Browser ID | Server identity | Orders |
| --- | --- | --- | --- | --- |
| a. Pixel only | `pixel` | Script storage per site and browser context. Safari clears it after `safari_script_storage_days` without a visit. Ignores `_xt`. | None | Pixel only. |
| b. Conventional | `conventional` | As pixel. | None | Pixel plus webhook with the same order ID, `webhook_retries` retries, one row per order (core upsert). No identifiers. |
| c. FPTA | `fpta` | Server-set cookie with lifetime `server_cookie_days`, capped at `safari_server_cookie_days` on Safari. Cookie, else `_xt` link, else new. Cookie and a different link merge the two browsers. | Login and checkout call identify with browser and identifiers. Webhook resolves the customer by identifiers. Rehydration attaches the browser's anonymous events and orders from the 28 days before identification. | As conventional, and the webhook carries email and phone. |
| d. FPTA without retroactive linking | `fpta_no_retro` | As FPTA. | As FPTA, but rehydration is off (`Identity::without_rehydration`). Only events stored after a browser is linked carry the customer. | As FPTA. |

Each user draws one Bernoulli value at `p_adblock`, shared across arms and held across every visit, device and purchase. Pixel and conventional suppress all browser events and pixels for that user. Both FPTA arms suppress browser events, pixels and browser-based identify calls only when the user draws blocker use and first-party suppression at `p_adblock_blocks_first_party`. Webhooks always arrive in the three arms that use them. A consenting FPTA webhook can still resolve checkout identifiers when the browser endpoint is blocked. Every purchase by the same sampled blocker user counts in the blocker stratum. A previous 10k summary showed 6,554 blocker purchases pooled over three seeds alongside a mean of 9,175 eligible purchases per seed. The matching fraction was 6,554 / 27,525 (23.8%). The summary now prints the pooled denominator.

**Consent gate.** `p_refuse_consent` is the probability of no affirmative grant. Of those users, a fraction set by `p_explicit_refusal_given_no_grant` explicitly refuse and the rest take no action. The state is fixed per user. Both non-grant states produce visible events without a browser or visit ID and clear an existing ID in the context. They prevent browser identify calls and checkout identifiers. Configs missing the split use 1, which preserves the legacy binary gate.

The harness calls the core components directly, so it skips the HTTP handlers' timestamp clamp and sends input timestamps as they are.

## Parameters

`eval/replay.json` holds every loss and collision parameter. Each entry has `value`, `source` (citation; currently a marked placeholder) and an optional `sweep` list. Optional `low`, `high` and `kind` fields are metadata.

| Parameter | Unit | Meaning |
| --- | --- | --- |
| `visit_gap_minutes` | minutes | Inactivity that starts a new visit. |
| `p_safari` | per device | Device's system browser is Safari. |
| `safari_script_storage_days` | days | Script-set storage lifetime on Safari since the last visit (pixel arms). |
| `server_cookie_days` | days | Server-set cookie lifetime since the last visit (FPTA arms). |
| `safari_server_cookie_days` | days | Cap on the server-set cookie on Safari (FPTA arms). |
| `p_refuse_consent` | per user | User gives no affirmative grant. |
| `p_explicit_refusal_given_no_grant` | per user without a grant | User explicitly refuses. |
| `p_cross_device` | per switchable purchasing row | Starts the first qualifying purchase visit on a second device. |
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

**Sweep.** The grid is the Cartesian product of all `sweep` lists, with other parameters at `value`. Each cell runs once per seed. One run replays every listed arm on the same world. `--central-only` uses the declared values. `--one-at-a-time` runs the central cell and then the minimum and maximum of each declared sweep, with all other values central.

## Oracle and scoring

For a purchase at time `t` and a window `W`, the eligible events are the purchaser's own input events with `t - W <= ts < t`. Same-timestamp events and the purchase itself are not eligible. The target is the first eligible event, with ties broken by input order. A purchase without an eligible event counts as `no_prior` and is not scored.

The attributed first touch is the earliest stored event in the window whose browser matches the order's browser or whose customer matches the order's resolved customer. Pixel and conventional have only the browser link. FPTA includes events attached by rehydration. FPTA without rehydration includes events recorded with a customer after identification, plus the order browser's events even when they have no customer. Each eligible purchase scores as one of:

- `correct`: the linked first event is the target.
- `wrong_other_user`: the linked first event belongs to another user.
- `wrong_first_event`: the linked first event is the purchaser's, but not the target (a truncated history).
- `unlinked`: no order row, no customer or browser on it, or no linked event in the window.
- `consent_violation`: the purchaser refused consent and the purchase has a linked first event. This replaces correct or wrong.

`wrong` is the sum of both wrong outcomes. `correct_mixed_history` counts correct purchases whose linked history also contains another user's events. The ad-blocker columns repeat the counts for purchases of ad-blocker users. `eligible` is the denominator for link outcome shares.

## Output

`results.csv` has one row per cell, seed and arm. It includes parameter values, both input purchase counts, explicit refusal and no-action purchase counts, and the number of switchable rows, assigned rows and purchases after an assigned switch with an eligible earlier-device event. The cross-device counts use the unbounded window.

Collision candidate counts include draws against the current group owner even when the group is full. The existing per-type user counts also count admitted pairs, one per joining member and type. Each admitted pair exposes both endpoints' orders. The per-window exposed and wrong counts are descriptive strata. An order can be exposed to several types, and a wrong link in a stratum need not be caused by that collision. Synthetic phones are unique per input row across groups. Only shared and reassigned phone collisions copy a phone.

Coverage is counted over all purchases. `observed_purchases` counts orders with a row. `recorded_with_correct_fields` requires a row with the matching storefront and order ID, the input timestamp as `first_seen`, and null amount and currency because OTTO supplies neither. `recorded_with_attribution` requires a linked first touch in the given window, which can be wrong or belong to an order with no eligible own history. `order_rows` counts all rows for the arm. `consent_identity_rows` counts stored event and order rows of non-granting users that carry a browser or customer.

Window columns report eligibility, link outcomes, coverage and blocker-stratum counts. FPTA arms also report `at_purchase_` columns captured after that purchase's deliveries and before the next replay step in its group. The ordinary columns use the group's final stored state. Both exclude same-timestamp events from attribution. The checked-in windows are unbounded, seven days and 28 days. The proposal can supply its own windows.

`summary.md` reports end-of-replay results. Coverage and eligibility counts are means per seed. Correct, wrong and unlinked shares use each seed's eligible orders, with mean and range across seeds. Blocker fractions and consent violation counts pool across seeds.

`paired.jsonl` records one outcome per cell, seed, user, order, arm and window. Pair arms within a cell and seed by user, generated order ID and window. Use the user as the resampling unit for a paired user bootstrap. `end` gives the final outcome and `at_purchase` gives the FPTA snapshot outcome. Pixel and conventional have null snapshots. The file also records consent state and blocker assignment. Compute confidence intervals outside replay.

## Limits

- OTTO supplies one session per synthetic user. The two-device switch and consent states are seeded scenarios.
- Collisions only form between neighbouring sessions in input order.
- `testdata/replay/sample.jsonl` (20 sessions) exercises the harness. Its results are a smoke test.
