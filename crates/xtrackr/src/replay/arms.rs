//! What each arm's server receives from one world. Pure: the replay runner applies the actions.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use uuid::Uuid;
use xtrackr_core::components::event::{BrowserFamily, Event};
use xtrackr_core::components::identity::IdentifierKind;
use xtrackr_core::components::order::{OrderReport, OrderSource};

use super::config::{Arm, Losses};
use super::world::{ARM_STREAM, Consent, Context, Kind, Link, Site, SplitMix64, World};

const DAY_MS: f64 = 86_400_000.0;

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Event(Event),
    /// The identify call (`/i`) or a browser link merge.
    Snapshot(usize),
    Identify {
        browsers: Vec<Uuid>,
        identifiers: Vec<(IdentifierKind, String)>,
        at: DateTime<Utc>,
    },
    /// A pixel or webhook order report. A webhook with identifiers resolves its customer first.
    Order {
        report: OrderReport,
        identifiers: Vec<(IdentifierKind, String)>,
    },
}

pub(super) struct Hosts {
    pub store: String,
    pub checkout: String,
}

impl Hosts {
    pub fn of(arm: Arm) -> Self {
        let label = arm.name().replace('_', "-");
        Self {
            store: format!("{label}.replay.example.test"),
            checkout: format!("checkout-{label}.replay.example.test"),
        }
    }
}

/// Client event IDs are unique across the database, so each arm gets its own copy.
pub(super) fn client_id(arm: Arm, world_id: Uuid) -> Uuid {
    Uuid::from_u128(world_id.as_u128() ^ (arm as u128 + 1))
}

fn live_id(
    storage: &HashMap<(Context, Site), (Uuid, i64)>,
    world: &World,
    losses: &Losses,
    fpta: bool,
    key: (Context, Site),
    now: i64,
) -> Option<Uuid> {
    let lifetime_days = match (fpta, world.safari(key.0)) {
        (false, false) => f64::INFINITY,
        (false, true) => losses.safari_script_storage_days,
        (true, false) => losses.server_cookie_days,
        (true, true) => losses
            .safari_server_cookie_days
            .min(losses.server_cookie_days),
    };
    storage
        .get(&key)
        .filter(|&&(_, set)| ((now - set) as f64) < lifetime_days * DAY_MS)
        .map(|&(id, _)| id)
}

pub(super) fn project(arm: Arm, world: &World, losses: &Losses, seed: u64) -> Vec<Action> {
    let hosts = Hosts::of(arm);
    let fpta = arm.fpta();
    let mut new_ids = SplitMix64::keyed(seed, world.users[0].session, ARM_STREAM + arm as u64);
    // Stored browser ID and the time it was last set, per storage context and site.
    let mut storage: HashMap<(Context, Site), (Uuid, i64)> = HashMap::new();
    let mut forwarded = None;
    let mut in_app_tokens = HashMap::new();
    let mut actions = Vec::with_capacity(world.steps.len() * 2);
    let mut purchase_index = 0;
    for step in &world.steps {
        let user = &world.users[step.user];
        let at = step.ts;
        let now = at.timestamp_millis();
        let visible = if fpta {
            !user.adblock_blocks_first_party
        } else {
            !user.adblock
        };
        let key = (step.context, step.site);
        let mut browser = None;
        let path = match step.site {
            Site::Store => format!("/product/{}", step.aid),
            Site::Checkout => format!("/checkout/{}", step.aid),
        };
        if visible {
            if user.consent == Consent::Granted {
                let cookie = live_id(&storage, world, losses, fpta, key, now);
                let link = if fpta {
                    match step.link {
                        Some(Link::Forwarded) => forwarded,
                        Some(Link::InApp(source)) => in_app_tokens.get(&source).copied(),
                        Some(Link::Checkout(source)) => {
                            live_id(&storage, world, losses, fpta, (source, Site::Store), now)
                        }
                        None => None,
                    }
                } else {
                    None
                };
                let id = cookie.or(link).unwrap_or_else(|| new_ids.uuid());
                storage.insert(key, (id, now));
                if fpta && step.site == Site::Store {
                    if matches!(step.context, Context::InApp { .. }) {
                        in_app_tokens.insert(step.context, id);
                    }
                    if forwarded.is_none()
                        && step.user == 0
                        && step.context == Context::Device(user.device)
                    {
                        forwarded = Some(id);
                    }
                }
                browser = Some(id);
                actions.push(Action::Event(event(
                    arm,
                    world,
                    step,
                    &hosts,
                    browser,
                    path.clone(),
                )));
                if let (Some(cookie), Some(link)) = (cookie, link)
                    && cookie != link
                {
                    actions.push(Action::Identify {
                        browsers: vec![cookie, link],
                        identifiers: Vec::new(),
                        at,
                    });
                }
                if fpta && step.login {
                    actions.push(Action::Identify {
                        browsers: vec![id],
                        identifiers: vec![(IdentifierKind::Email, user.email.clone())],
                        at,
                    });
                }
            } else {
                // Refusal: no ID, and the server clears an existing cookie.
                storage.remove(&key);
                actions.push(Action::Event(event(
                    arm,
                    world,
                    step,
                    &hosts,
                    None,
                    path.clone(),
                )));
            }
        }
        let Some(purchase) = &step.purchase else {
            continue;
        };
        let mut identifiers = Vec::new();
        if fpta && user.consent == Consent::Granted {
            if purchase.email {
                identifiers.push((IdentifierKind::Email, user.email.clone()));
            }
            if purchase.phone {
                identifiers.push((IdentifierKind::Phone, user.phone.clone()));
            }
        }
        if let Some(id) = browser
            && fpta
            && !identifiers.is_empty()
        {
            actions.push(Action::Identify {
                browsers: vec![id],
                identifiers: identifiers.clone(),
                at,
            });
        }
        let report = |source, browser_id, path| OrderReport {
            site: hosts.store.clone(),
            order_id: purchase.order_id.clone(),
            source,
            at,
            browser_id,
            customer_id: None,
            value_cents: None,
            currency: None,
            path,
            referrer: None,
            utm_source: None,
            utm_medium: None,
            utm_campaign: None,
        };
        let (slots, pixel_slot) = match arm {
            Arm::Pixel => (1, 0),
            _ => (losses.webhook_retries as u32 + 2, purchase.pixel_slot),
        };
        for slot in 0..slots {
            if slot != pixel_slot {
                actions.push(Action::Order {
                    report: report(OrderSource::Webhook, None, None),
                    identifiers: identifiers.clone(),
                });
            } else if visible {
                actions.push(Action::Order {
                    report: report(OrderSource::Pixel, browser, Some(path.clone())),
                    identifiers: Vec::new(),
                });
            }
        }
        if fpta {
            actions.push(Action::Snapshot(purchase_index));
        }
        purchase_index += 1;
    }
    actions
}

fn event(
    arm: Arm,
    world: &World,
    step: &super::world::Step,
    hosts: &Hosts,
    browser: Option<Uuid>,
    path: String,
) -> Event {
    let consent = world.users[step.user].consent == Consent::Granted;
    Event {
        client_id: client_id(arm, step.client_id),
        site: match step.site {
            Site::Store => hosts.store.clone(),
            Site::Checkout => hosts.checkout.clone(),
        },
        browser_id: browser,
        session_id: consent.then_some(step.visit),
        ts: step.ts,
        name: match step.kind {
            Kind::Clicks => "pageview",
            Kind::Carts => "cart",
            Kind::Orders => "order",
        }
        .into(),
        path,
        referrer: None,
        utm_source: None,
        utm_medium: None,
        utm_campaign: None,
        browser_family: match step.context {
            Context::InApp { .. } => BrowserFamily::InApp,
            context if world.safari(context) => BrowserFamily::Safari,
            Context::Device(_) | Context::SecondDevice(_) => BrowserFamily::Chrome,
        },
        order_id: step.purchase.as_ref().map(|p| p.order_id.clone()),
        value_cents: None,
        currency: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::config::{PurchaseUnit, TimestampUnit, tests::losses};
    use crate::replay::world::{Collisions, InputEvent, Member, Session, realise};

    const DAY: i64 = 86_400_000;

    fn world(losses: &Losses, sessions: &[(&[(i64, Kind)], Collisions)]) -> World {
        let members = sessions
            .iter()
            .enumerate()
            .map(|(index, (events, collisions))| Member {
                ordinal: index as u64,
                session: Session {
                    session: index as i64 + 10,
                    events: events
                        .iter()
                        .map(|&(ts, kind)| InputEvent { aid: 1, ts, kind })
                        .collect(),
                },
                collisions: *collisions,
            })
            .collect();
        realise(members, losses, 3, PurchaseUnit::Item, TimestampUnit::Ms).unwrap()
    }

    fn browsers(actions: &[Action]) -> Vec<Option<Uuid>> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::Event(event) => Some(event.browser_id),
                _ => None,
            })
            .collect()
    }

    const VISITS: &[(i64, Kind)] = &[
        (0, Kind::Clicks),
        (8 * DAY, Kind::Clicks),
        (8 * DAY + 1, Kind::Orders),
    ];

    #[test]
    fn second_device_has_fresh_storage_and_uses_email_for_identity() {
        let mut losses = losses();
        losses.p_cross_device = 1.0;
        losses.p_login = 1.0;
        let events = [
            (0, Kind::Clicks),
            (DAY, Kind::Clicks),
            (DAY + 1, Kind::Orders),
        ];
        let sessions = [(events.as_slice(), Collisions::default())];
        let switched = world(&losses, &sessions);
        assert!(switched.users[0].cross_device);
        assert_ne!(switched.steps[0].visit, switched.steps[1].visit);
        for arm in [Arm::Pixel, Arm::Conventional, Arm::Fpta, Arm::FptaNoRetro] {
            let actions = project(arm, &switched, &losses, 3);
            let ids = browsers(&actions);
            assert_ne!(ids[0], ids[1]);
            assert_eq!(ids[1], ids[2]);
            let identified: Vec<_> = actions
                .iter()
                .filter_map(|action| match action {
                    Action::Identify {
                        browsers,
                        identifiers,
                        ..
                    } => Some((browsers, identifiers)),
                    _ => None,
                })
                .collect();
            if arm.fpta() {
                assert_eq!(identified[0].0.as_slice(), &[ids[0].unwrap()]);
                assert_eq!(identified[1].0.as_slice(), &[ids[1].unwrap()]);
                assert_eq!(identified[0].1, identified[1].1);
            } else {
                assert!(identified.is_empty());
            }
        }
        losses.p_cross_device = 0.0;
        let single = world(&losses, &sessions);
        assert!(!single.users[0].cross_device);
        assert_eq!(single.steps[0].context, single.steps[1].context);
    }

    #[test]
    fn adblock_only_suppresses_client_actions_on_blocked_endpoints() {
        let mut losses = losses();
        losses.p_adblock = 1.0;
        losses.p_login = 1.0;
        for blocks_first_party in [false, true] {
            losses.p_adblock_blocks_first_party = f64::from(blocks_first_party);
            let blocked = world(&losses, &[(VISITS, Collisions::default())]);
            for arm in [Arm::Pixel, Arm::Conventional, Arm::Fpta, Arm::FptaNoRetro] {
                let actions = project(arm, &blocked, &losses, 3);
                let visible = arm.fpta() && !blocks_first_party;
                assert_eq!(
                    browsers(&actions).len(),
                    if visible { VISITS.len() } else { 0 }
                );
                assert_eq!(actions.iter().filter(|action| matches!(action, Action::Order { report, .. } if report.source == OrderSource::Pixel)).count(), usize::from(visible));
                assert_eq!(actions.iter().filter(|action| matches!(action, Action::Order { report, .. } if report.source == OrderSource::Webhook)).count(), usize::from(arm != Arm::Pixel) * 2);
                assert_eq!(
                    actions
                        .iter()
                        .any(|action| matches!(action, Action::Identify { .. })),
                    visible
                );
            }
        }
    }

    #[test]
    fn checkout_drops_expired_source_and_forwarded_token_keeps_emitted_id() {
        let mut losses = losses();
        losses.server_cookie_days = 7.0;
        losses.p_checkout_domain = 1.0;
        let events = [(0, Kind::Clicks), (8 * DAY, Kind::Orders)];
        let checkout = world(&losses, &[(events.as_slice(), Collisions::default())]);
        let ids = browsers(&project(Arm::Fpta, &checkout, &losses, 3));
        assert_ne!(ids[0], ids[1]);

        let owner = [(0, Kind::Clicks), (8 * DAY, Kind::Clicks)];
        let recipient = [(8 * DAY + 1, Kind::Clicks)];
        let shared = Collisions {
            forwarded_link: true,
            ..Collisions::default()
        };
        let forwarded = world(
            &losses,
            &[
                (owner.as_slice(), Collisions::default()),
                (recipient.as_slice(), shared),
            ],
        );
        let ids = browsers(&project(Arm::Fpta, &forwarded, &losses, 3));
        assert_ne!(ids[0], ids[1]);
        assert_eq!(ids[0], ids[2]);
    }

    #[test]
    fn safari_script_storage_expires_only_for_pixel_arms() {
        let mut losses = losses();
        losses.p_safari = 1.0;
        losses.safari_script_storage_days = 7.0;
        let world = world(&losses, &[(VISITS, Collisions::default())]);
        let pixel = browsers(&project(Arm::Pixel, &world, &losses, 3));
        assert_ne!(pixel[0], pixel[1]);
        assert_eq!(pixel[1], pixel[2]);
        let fpta = browsers(&project(Arm::Fpta, &world, &losses, 3));
        assert_eq!(fpta[0], fpta[2]);
    }

    #[test]
    fn webhook_deliveries_and_checkout_identify() {
        let mut losses = losses();
        losses.webhook_retries = 2.0;
        let world = world(&losses, &[(VISITS, Collisions::default())]);
        let count = |arm| {
            let actions = project(arm, &world, &losses, 3);
            let orders = actions
                .iter()
                .filter(|a| matches!(a, Action::Order { .. }))
                .count();
            let identifies = actions
                .iter()
                .filter(|a| matches!(a, Action::Identify { .. }))
                .count();
            (orders, identifies)
        };
        assert_eq!(count(Arm::Pixel), (1, 0));
        assert_eq!(count(Arm::Conventional), (4, 0));
        assert_eq!(count(Arm::Fpta), (4, 1));
    }

    /// The consent gate: a refusing user who shares a device, email and phone with a consenting
    /// user, logs in, checks out, and arrives through that user's forwarded link still sends
    /// no browser ID and no identifier in any arm.
    #[test]
    fn refusal_sends_no_browser_id_and_no_identifier_in_any_arm() {
        let mut losses = losses();
        losses.p_login = 1.0;
        losses.p_checkout_phone = 1.0;
        losses.p_checkout_domain = 1.0;
        let later: Vec<_> = VISITS
            .iter()
            .map(|&(ts, kind)| (ts + 3_600_000, kind))
            .collect();
        let shared = Collisions {
            device: true,
            email: true,
            phone: true,
            reassigned_phone: false,
            forwarded_link: true,
        };
        let mut world = world(
            &losses,
            &[(VISITS, Collisions::default()), (&later, shared)],
        );
        world.users[1].consent = Consent::Refused;
        let refused_at: Vec<_> = world
            .steps
            .iter()
            .filter(|s| s.user == 1)
            .map(|s| s.ts)
            .collect();
        for arm in [Arm::Pixel, Arm::Conventional, Arm::Fpta, Arm::FptaNoRetro] {
            let actions = project(arm, &world, &losses, 3);
            for action in &actions {
                match action {
                    Action::Event(event) if refused_at.contains(&event.ts) => {
                        assert_eq!((event.browser_id, event.session_id), (None, None));
                    }
                    Action::Identify { at, .. } => assert!(!refused_at.contains(at)),
                    Action::Order {
                        report,
                        identifiers,
                    } if refused_at.contains(&report.at) => {
                        assert_eq!(report.browser_id, None);
                        assert!(identifiers.is_empty());
                    }
                    _ => {}
                }
            }
            // The consenting user is still identified in FPTA arms.
            assert_eq!(
                actions.iter().any(|a| matches!(a, Action::Identify { .. })),
                arm.fpta()
            );
        }
    }
}
