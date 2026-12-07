//! One seeded realisation of every loss and collision for a group of sessions.
//! It depends only on the input, the seed, and the cell; every arm projects the same world.
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::config::{Losses, PurchaseUnit, TimestampUnit};

#[derive(Deserialize, Serialize)]
pub(super) struct Session {
    pub session: i64,
    pub events: Vec<InputEvent>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(super) struct InputEvent {
    pub aid: i64,
    pub ts: i64,
    #[serde(rename = "type")]
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Clicks,
    Carts,
    Orders,
}

pub(super) struct SplitMix64(pub u64);

impl SplitMix64 {
    /// Stream `stream` of session `session` under `seed`. Streams do not shift each other.
    pub fn keyed(seed: u64, session: i64, stream: u64) -> Self {
        let mut key = Self(session as u64 ^ stream.wrapping_mul(0xd1b5_4a32_d192_ed03));
        Self(seed ^ key.next())
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }

    /// Always consumes one draw, so a different probability keeps later draws aligned.
    pub fn chance(&mut self, probability: f64) -> bool {
        let fraction = (self.next() >> 11) as f64 / (1_u64 << 53) as f64;
        fraction < probability
    }

    pub fn uuid(&mut self) -> Uuid {
        uuid::Builder::from_random_bytes(
            (u128::from(self.next()) << 64 | u128::from(self.next())).to_be_bytes(),
        )
        .into_uuid()
    }
}

const GROUP_STREAM: u64 = 1;
const USER_STREAM: u64 = 2;
const ID_STREAM: u64 = 3;
pub(super) const ARM_STREAM: u64 = 4;
const CROSS_DEVICE_STREAM: u64 = 8;
const CONSENT_STREAM: u64 = 9;

/// What a session shares with the first session of its group.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Collisions {
    pub device: bool,
    pub email: bool,
    pub phone: bool,
    pub reassigned_phone: bool,
    pub forwarded_link: bool,
}

impl Collisions {
    pub const NAMES: [&str; 5] = [
        "shared_device",
        "shared_email",
        "shared_phone",
        "reassigned_phone",
        "forwarded_link",
    ];

    pub fn flags(self) -> [bool; 5] {
        [
            self.device,
            self.email,
            self.phone,
            self.reassigned_phone,
            self.forwarded_link,
        ]
    }
}

pub(super) struct Member {
    pub ordinal: u64,
    pub session: Session,
    pub collisions: Collisions,
}

/// Cuts the input stream into groups. A session joins the open group when it draws at least
/// one collision with that group's first session and the group is not full.
pub(super) struct Grouper {
    seed: u64,
    open: Vec<Member>,
    next_ordinal: u64,
    pub candidates: [u64; 5],
}

impl Grouper {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            open: Vec::new(),
            next_ordinal: 0,
            candidates: [0; 5],
        }
    }

    pub fn push(&mut self, session: Session, losses: &Losses) -> Option<Vec<Member>> {
        let mut rng = SplitMix64::keyed(self.seed, session.session, GROUP_STREAM);
        let collisions = Collisions {
            device: rng.chance(losses.p_shared_device),
            email: rng.chance(losses.p_shared_email),
            phone: rng.chance(losses.p_shared_phone),
            reassigned_phone: rng.chance(losses.p_reassigned_phone),
            forwarded_link: rng.chance(losses.p_forwarded_link),
        };
        let ordinal = self.next_ordinal;
        self.next_ordinal += 1;
        if !self.open.is_empty() {
            for (count, flag) in self.candidates.iter_mut().zip(collisions.flags()) {
                *count += u64::from(flag);
            }
        }
        if !self.open.is_empty()
            && (self.open.len() as f64) < losses.max_group_size
            && collisions != Collisions::default()
        {
            self.open.push(Member {
                ordinal,
                session,
                collisions,
            });
            return None;
        }
        let first = Member {
            ordinal,
            session,
            collisions: Collisions::default(),
        };
        let closed = std::mem::replace(&mut self.open, vec![first]);
        (!closed.is_empty()).then_some(closed)
    }

    pub fn finish(&mut self) -> Option<Vec<Member>> {
        (!self.open.is_empty()).then(|| std::mem::take(&mut self.open))
    }
}

/// A browser storage context: a device's system browser, or one in-app browser visit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Context {
    Device(usize),
    SecondDevice(usize),
    InApp { user: usize, visit: usize },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Site {
    Store,
    Checkout,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Consent {
    Granted,
    Refused,
    NoAction,
}

pub(super) struct User {
    pub session: i64,
    pub device: usize,
    pub cross_device: bool,
    pub switchable: bool,
    pub consent: Consent,
    pub adblock: bool,
    pub adblock_blocks_first_party: bool,
    pub email: String,
    pub phone: String,
    pub collisions: Collisions,
    /// Safari system browser; the draw of the device's owner counts.
    safari_draw: bool,
    second_safari: bool,
}

pub(super) enum Link {
    Forwarded,
    InApp(Context),
    Checkout(Context),
}

pub(super) struct Step {
    pub user: usize,
    pub client_id: Uuid,
    pub ts: DateTime<Utc>,
    pub kind: Kind,
    pub aid: i64,
    pub visit: Uuid,
    pub context: Context,
    pub site: Site,
    /// A decorated link (`_xt`) carrying the ID stored in this context and site.
    pub link: Option<Link>,
    pub login: bool,
    pub purchase: Option<Purchase>,
}

pub(super) struct Purchase {
    pub order_id: String,
    pub email: bool,
    pub phone: bool,
    /// Position of the pixel among the pixel and webhook deliveries.
    pub pixel_slot: u32,
    pub cross_device: bool,
}

pub(super) struct World {
    pub users: Vec<User>,
    /// All sessions' events in time order (ties: group order, then input order).
    pub steps: Vec<Step>,
    pub item_purchases: u64,
    pub generated_orders: u64,
}

impl World {
    pub fn safari(&self, context: Context) -> bool {
        match context {
            Context::Device(device) => self.users[device].safari_draw,
            Context::SecondDevice(user) => self.users[user].second_safari,
            Context::InApp { .. } => false,
        }
    }
}

pub(super) fn realise(
    members: Vec<Member>,
    losses: &Losses,
    seed: u64,
    unit: PurchaseUnit,
    ts_unit: TimestampUnit,
) -> Result<World> {
    let mut users: Vec<User> = Vec::with_capacity(members.len());
    let mut steps = Vec::new();
    let (mut item_purchases, mut generated_orders) = (0, 0);
    let gap_ms = (losses.visit_gap_minutes * 60_000.0) as i64;
    for (user, member) in members.into_iter().enumerate() {
        let session = member.session.session;
        let collisions = member.collisions;
        let mut rng = SplitMix64::keyed(seed, session, USER_STREAM);
        let mut ids = SplitMix64::keyed(seed, session, ID_STREAM);
        let safari_draw = rng.chance(losses.p_safari);
        let grant = !rng.chance(losses.p_refuse_consent);
        let mut consent_rng = SplitMix64::keyed(seed, session, CONSENT_STREAM);
        let refuses = consent_rng.chance(losses.p_explicit_refusal_given_no_grant);
        let consent = if grant {
            Consent::Granted
        } else if refuses {
            Consent::Refused
        } else {
            Consent::NoAction
        };
        let adblock = rng.chance(losses.p_adblock);
        let blocks_first_party = rng.chance(losses.p_adblock_blocks_first_party);
        let adblock_blocks_first_party = adblock && blocks_first_party;
        let mut email = format!("u{:016x}@example.test", ids.next());
        ids.next(); // Keep existing seeded IDs aligned after replacing random phones.
        ensure!(
            member.ordinal < 100_000_000_000_000,
            "too many rows for unique synthetic phones"
        );
        let mut phone = format!("+1{:014}", member.ordinal);
        if let Some(first) = users.first() {
            if collisions.email {
                email.clone_from(&first.email);
            }
            if collisions.phone || collisions.reassigned_phone {
                phone.clone_from(&first.phone);
            }
        }
        let device = if collisions.device { 0 } else { user };
        let mut cross_device_rng = SplitMix64::keyed(seed, session, CROSS_DEVICE_STREAM);
        let switch_device = cross_device_rng.chance(losses.p_cross_device);
        users.push(User {
            session,
            device,
            cross_device: false,
            switchable: false,
            consent,
            adblock,
            adblock_blocks_first_party,
            email,
            phone,
            collisions,
            safari_draw,
            second_safari: cross_device_rng.chance(losses.p_safari),
        });

        // Timestamps, order check, and purchase units.
        let mut kept: Vec<(InputEvent, i64)> = Vec::with_capacity(member.session.events.len());
        let mut last_order = None;
        for (index, input) in member.session.events.into_iter().enumerate() {
            let ts = match ts_unit {
                TimestampUnit::Ms => DateTime::from_timestamp_millis(input.ts),
                TimestampUnit::S => DateTime::<Utc>::from_timestamp(input.ts, 0),
            }
            .with_context(|| format!("invalid timestamp at event {index}"))?;
            let millis = ts.timestamp_millis();
            ensure!(
                kept.last().is_none_or(|&(_, last)| millis >= last),
                "events must be in timestamp order (event {index})"
            );
            if input.kind == Kind::Orders {
                item_purchases += 1;
                if last_order == Some(millis) {
                    if unit == PurchaseUnit::Order {
                        continue;
                    }
                } else {
                    generated_orders += 1;
                    last_order = Some(millis);
                }
            }
            kept.push((input, millis));
        }

        let mut visits: Vec<std::ops::Range<usize>> = Vec::new();
        for index in 0..kept.len() {
            if index == 0 || kept[index].1 - kept[index - 1].1 >= gap_ms {
                visits.push(index..index + 1);
            } else if let Some(visit) = visits.last_mut() {
                visit.end = index + 1;
            }
        }
        let switchable_at = visits
            .iter()
            .skip(1)
            .find(|range| {
                kept[(*range).clone()]
                    .iter()
                    .any(|(event, _)| event.kind == Kind::Orders)
            })
            .map(|range| range.start);
        let switch_at = switchable_at.filter(|_| switch_device);
        users[user].switchable = switchable_at.is_some();
        users[user].cross_device = switch_at.is_some();
        for (visit, range) in visits.into_iter().enumerate() {
            let in_app = rng.chance(losses.p_inapp);
            let carry = rng.chance(losses.p_inapp_link_carry);
            let login = rng.chance(losses.p_login);
            let visit_id = ids.uuid();
            let length = range.len();
            for (position, index) in range.enumerate() {
                let (input, millis) = kept[index];
                let context = if in_app && position == 0 {
                    Context::InApp { user, visit }
                } else if switch_at.is_some_and(|switch| index >= switch) {
                    Context::SecondDevice(user)
                } else {
                    Context::Device(device)
                };
                let mut link = None;
                if collisions.forwarded_link && visit == 0 && position == 0 {
                    link = Some(Link::Forwarded);
                }
                if in_app && carry && position == 1 {
                    link = Some(Link::InApp(Context::InApp { user, visit }));
                }
                let mut site = Site::Store;
                let purchase = (input.kind == Kind::Orders).then(|| {
                    let checkout = rng.chance(losses.p_checkout_domain);
                    let checkout_carry = rng.chance(losses.p_checkout_link_carry);
                    let email = rng.chance(losses.p_checkout_email);
                    let phone = rng.chance(losses.p_checkout_phone);
                    let pixel_slot = (rng.next() % (losses.webhook_retries as u64 + 2)) as u32;
                    if checkout {
                        site = Site::Checkout;
                        link = checkout_carry.then_some(Link::Checkout(context));
                    }
                    Purchase {
                        order_id: ids.uuid().to_string(),
                        email,
                        phone,
                        pixel_slot,
                        cross_device: switch_at.is_some_and(|switch| index >= switch),
                    }
                });
                steps.push(Step {
                    user,
                    client_id: ids.uuid(),
                    ts: DateTime::from_timestamp_millis(millis).context("timestamp")?,
                    kind: input.kind,
                    aid: input.aid,
                    visit: visit_id,
                    context,
                    site,
                    link,
                    login: login && position == usize::from(in_app && length > 1),
                    purchase,
                });
            }
        }
    }
    steps.sort_by_key(|step| step.ts);
    Ok(World {
        users,
        steps,
        item_purchases,
        generated_orders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::config::tests::losses;

    pub fn session(id: i64, events: &[(i64, Kind)]) -> Session {
        Session {
            session: id,
            events: events
                .iter()
                .map(|&(ts, kind)| InputEvent { aid: 1, ts, kind })
                .collect(),
        }
    }

    fn member(session: Session) -> Member {
        Member {
            ordinal: session.session.unsigned_abs(),
            session,
            collisions: Collisions::default(),
        }
    }

    #[test]
    fn purchase_units_and_visits() -> Result<()> {
        let gap = 30 * 60_000;
        let events = [
            (0, Kind::Clicks),
            (gap - 1, Kind::Orders),
            (gap - 1, Kind::Orders),
            (2 * gap - 1, Kind::Orders),
        ];
        let items = realise(
            vec![member(session(1, &events))],
            &losses(),
            7,
            PurchaseUnit::Item,
            TimestampUnit::Ms,
        )?;
        assert_eq!((items.item_purchases, items.generated_orders), (3, 2));
        assert_eq!(items.steps.len(), 4);
        assert_eq!(items.steps[0].visit, items.steps[2].visit);
        assert_ne!(items.steps[2].visit, items.steps[3].visit);
        let orders = realise(
            vec![member(session(1, &events))],
            &losses(),
            7,
            PurchaseUnit::Order,
            TimestampUnit::Ms,
        )?;
        assert_eq!((orders.item_purchases, orders.generated_orders), (3, 2));
        assert_eq!(orders.steps.len(), 3);
        // Same seed, same draws: the first client ID does not depend on the unit.
        assert_eq!(orders.steps[0].client_id, items.steps[0].client_id);
        let seconds = events.map(|(ms, kind)| (ms / 1000, kind));
        assert!(
            realise(
                vec![member(session(1, &seconds))],
                &losses(),
                7,
                PurchaseUnit::Item,
                TimestampUnit::S,
            )
            .is_ok()
        );
        let unsorted = [(5, Kind::Clicks), (4, Kind::Clicks)];
        assert!(
            realise(
                vec![member(session(1, &unsorted))],
                &losses(),
                7,
                PurchaseUnit::Item,
                TimestampUnit::Ms,
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn adblock_is_one_seeded_draw_per_user() -> Result<()> {
        let mut losses = losses();
        losses.p_adblock = 0.25;
        let events = [(0, Kind::Clicks), (1, Kind::Orders), (2, Kind::Orders)];
        let mut blocked_users = 0;
        for id in 0..1024 {
            let world = realise(
                vec![member(session(id, &events))],
                &losses,
                1,
                PurchaseUnit::Order,
                TimestampUnit::Ms,
            )?;
            let mut counts = crate::replay::WorldCounts::default();
            let truth = crate::replay::truth(&world, &mut counts);
            let blocked = world.users[0].adblock;
            assert!(
                truth
                    .purchases
                    .iter()
                    .all(|purchase| purchase.adblock == blocked)
            );
            assert_eq!(counts.adblock_purchases, u64::from(blocked) * 2);
            blocked_users += usize::from(blocked);
        }
        assert!((200..=310).contains(&blocked_users), "{blocked_users}");
        Ok(())
    }

    #[test]
    fn groups_form_only_on_collisions_and_stop_at_the_cap() {
        let mut losses = losses();
        let mut grouper = Grouper::new(1);
        assert!(grouper.push(session(1, &[]), &losses).is_none());
        let closed = grouper.push(session(2, &[]), &losses);
        assert_eq!(closed.map(|group| group.len()), Some(1));
        losses.p_shared_email = 1.0;
        losses.max_group_size = 2.0;
        assert!(grouper.push(session(3, &[]), &losses).is_none());
        let full = grouper.push(session(4, &[]), &losses).map(|group| {
            group
                .iter()
                .map(|member| (member.session.session, member.collisions.email))
                .collect::<Vec<_>>()
        });
        assert_eq!(full, Some(vec![(2, false), (3, true)]));
        assert_eq!(grouper.finish().map(|group| group.len()), Some(1));
    }
}
