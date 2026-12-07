use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;
use xtrackr_core::components::event::{BrowserFamily, Event};

use super::{CHECKOUT_SITE, Config, Mode, SITE, TimestampUnit};

const VISIT_GAP_MS: i64 = 30 * 60 * 1000;
const SAFARI_EXPIRY_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Deserialize)]
pub(super) struct Session {
    pub session: i64,
    pub events: Vec<InputEvent>,
}

#[derive(Deserialize)]
pub(super) struct InputEvent {
    aid: i64,
    ts: i64,
    #[serde(rename = "type")]
    kind: Kind,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Clicks,
    Carts,
    Orders,
}

#[derive(Debug, PartialEq)]
pub(super) struct Step {
    pub event: Event,
    pub login: Option<Uuid>,
    pub pixel_index: u32,
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }

    fn chance(&mut self, probability: f64) -> bool {
        let fraction = (self.next() >> 11) as f64 / (1_u64 << 53) as f64;
        fraction < probability
    }

    fn uuid(&mut self) -> Uuid {
        uuid::Builder::from_random_bytes(
            (u128::from(self.next()) << 64 | u128::from(self.next())).to_be_bytes(),
        )
        .into_uuid()
    }
}

pub(super) fn simulate(config: &Config, session: Session) -> Result<Vec<Step>> {
    let mut rng = SplitMix64(config.seed ^ SplitMix64(session.session as u64).next());
    let mut delivery = SplitMix64(rng.next());
    let mut ids = SplitMix64(rng.next());
    let mut event_ids = SplitMix64(rng.next());
    let fpta = config.mode == Mode::Fpta;
    let safari = rng.chance(config.p_safari);
    let consent = !rng.chance(config.p_refuse);
    let family = if safari {
        BrowserFamily::Safari
    } else {
        BrowserFamily::Chrome
    };
    let mut system_browser = None;
    let mut system_last_seen = None;
    let mut browser = None;
    let mut visit_id = None;
    let mut previous = None;
    let mut in_app = false;
    let mut carry_handoff = false;
    let mut login_pending = false;
    let mut steps = Vec::with_capacity(session.events.len());

    let mut events = session.events.into_iter().peekable();
    let mut index = 0;
    while let Some(input) = events.next() {
        let ts = match config.ts_unit {
            TimestampUnit::Ms => DateTime::from_timestamp_millis(input.ts),
            TimestampUnit::S => DateTime::<Utc>::from_timestamp(input.ts, 0),
        }
        .with_context(|| format!("invalid timestamp at event {index}"))?;
        let millis = ts.timestamp_millis();
        ensure!(
            previous.is_none_or(|last| millis >= last),
            "events must be in timestamp order (event {index})"
        );
        if previous.is_none_or(|last| millis - last >= VISIT_GAP_MS) {
            in_app = rng.chance(config.p_inapp);
            login_pending = rng.chance(config.p_login);
            carry_handoff = rng.chance(config.p_link_carry);
            visit_id = consent.then(|| ids.uuid());
            if in_app {
                browser = consent.then(|| ids.uuid());
            } else {
                if safari
                    && !fpta
                    && system_last_seen.is_some_and(|last| millis - last >= SAFARI_EXPIRY_MS)
                {
                    system_browser = None;
                }
                browser = system_browser.or_else(|| consent.then(|| ids.uuid()));
            }
        } else if in_app {
            in_app = false;
            if !fpta || !carry_handoff {
                browser = consent.then(|| ids.uuid());
            }
        }
        previous = Some(millis);
        if !in_app {
            system_browser = browser;
            system_last_seen = Some(millis);
        }

        let (name, order_id) = match input.kind {
            Kind::Clicks => ("pageview", None),
            Kind::Carts => ("cart", None),
            Kind::Orders => ("order", Some(format!("{}-{index}", session.session))),
        };
        let mut event_browser = browser;
        let mut site = SITE;
        let mut path = format!("/product/{}", input.aid);
        let continues_visit = events.peek().is_some_and(|next| {
            let gap = i128::from(next.ts) - i128::from(input.ts);
            gap * i128::from(config.ts_unit.millis()) < i128::from(VISIT_GAP_MS)
        });
        let login = if fpta && (!in_app || !continues_visit) && std::mem::take(&mut login_pending) {
            browser
        } else {
            None
        };
        let mut pixel_index = 0;
        if order_id.is_some() {
            if rng.chance(config.p_xdomain) {
                site = CHECKOUT_SITE;
                path = format!("/checkout/{}", input.aid);
                if !fpta {
                    event_browser = consent.then(|| ids.uuid());
                }
            }
            if let Some(retries) = config.webhook {
                pixel_index = (delivery.next() % (u64::from(retries) + 2)) as u32;
            }
        }
        steps.push(Step {
            event: Event {
                client_id: event_ids.uuid(),
                site: site.into(),
                browser_id: event_browser,
                session_id: visit_id,
                ts,
                name: name.into(),
                path,
                referrer: None,
                utm_source: None,
                utm_medium: None,
                utm_campaign: None,
                browser_family: if in_app { BrowserFamily::InApp } else { family },
                order_id,
                value_cents: None,
                currency: None,
            },
            login,
            pixel_index,
        });
        index += 1;
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(user: i64, events: &[(i64, Kind)]) -> Session {
        Session {
            session: user,
            events: events
                .iter()
                .map(|&(ts, kind)| InputEvent { aid: 1, ts, kind })
                .collect(),
        }
    }

    #[test]
    fn deterministic_per_user_and_paired_between_modes() -> Result<()> {
        let mut config = Config {
            seed: 42,
            p_refuse: 0.0,
            p_inapp: 1.0,
            webhook: Some(5),
            ..Config::default()
        };
        let events = [(0, Kind::Clicks), (1, Kind::Carts), (2, Kind::Orders)];
        let first = simulate(&config, session(17, &events))?;
        let second_user = simulate(&config, session(18, &events))?;
        assert_eq!(first, simulate(&config, session(17, &events))?);
        assert_ne!(first[0].event.client_id, second_user[0].event.client_id);
        config.mode = Mode::Baseline;
        let baseline = simulate(&config, session(17, &events))?;
        for (fpta, baseline) in first.iter().zip(baseline) {
            assert_eq!(fpta.event.client_id, baseline.event.client_id);
            assert_eq!(fpta.pixel_index, baseline.pixel_index);
            assert_eq!(fpta.event.browser_family, baseline.event.browser_family);
            assert_eq!(fpta.event.path, baseline.event.path);
        }
        Ok(())
    }

    #[test]
    fn splits_at_thirty_minutes_and_accepts_both_timestamp_units() -> Result<()> {
        let mut config = Config {
            p_inapp: 0.0,
            p_refuse: 0.0,
            ..Config::default()
        };
        let events = [
            (0, Kind::Clicks),
            (VISIT_GAP_MS - 1_000, Kind::Carts),
            (2 * VISIT_GAP_MS - 1_000, Kind::Orders),
        ];
        let ms = simulate(&config, session(1, &events))?;
        assert!(ms[0].event.session_id.is_some());
        assert_eq!(ms[0].event.session_id, ms[1].event.session_id);
        assert_ne!(ms[1].event.session_id, ms[2].event.session_id);
        config.ts_unit = TimestampUnit::S;
        let seconds = events.map(|(ms, kind)| (ms / 1_000, kind));
        assert_eq!(ms, simulate(&config, session(1, &seconds))?);
        Ok(())
    }

    #[test]
    fn only_baseline_safari_expires_at_seven_days() -> Result<()> {
        let mut config = Config {
            mode: Mode::Baseline,
            p_safari: 1.0,
            p_inapp: 0.0,
            p_refuse: 0.0,
            ..Config::default()
        };
        let events = [
            (0, Kind::Clicks),
            (SAFARI_EXPIRY_MS - 1, Kind::Clicks),
            (2 * SAFARI_EXPIRY_MS - 1, Kind::Clicks),
        ];
        let baseline = simulate(&config, session(1, &events))?;
        assert_eq!(baseline[0].event.browser_id, baseline[1].event.browser_id);
        assert_ne!(baseline[1].event.browser_id, baseline[2].event.browser_id);
        config.mode = Mode::Fpta;
        let fpta = simulate(&config, session(1, &events))?;
        assert_eq!(fpta[0].event.browser_id, fpta[2].event.browser_id);
        config.mode = Mode::Baseline;
        config.p_safari = 0.0;
        let chrome = simulate(&config, session(1, &events))?;
        assert_eq!(chrome[0].event.browser_id, chrome[2].event.browser_id);
        Ok(())
    }

    #[test]
    fn handoff_checkout_and_refusal_control_browser_identity() -> Result<()> {
        let mut config = Config {
            p_inapp: 1.0,
            p_login: 1.0,
            p_refuse: 0.0,
            p_xdomain: 1.0,
            p_link_carry: 1.0,
            ..Config::default()
        };
        let events = [(0, Kind::Clicks), (1, Kind::Carts), (2, Kind::Orders)];
        let carried = simulate(&config, session(1, &events))?;
        assert_eq!(carried[0].event.browser_family, BrowserFamily::InApp);
        assert_ne!(carried[1].event.browser_family, BrowserFamily::InApp);
        assert!(carried[0].event.browser_id.is_some());
        assert_eq!(carried[0].event.browser_id, carried[1].event.browser_id);
        assert_eq!(carried[1].event.browser_id, carried[2].event.browser_id);
        assert_eq!(carried[1].event.site, SITE);
        assert_eq!(carried[2].event.site, CHECKOUT_SITE);
        assert_eq!(carried[1].login, carried[1].event.browser_id);
        config.p_link_carry = 0.0;
        let lost = simulate(&config, session(1, &events))?;
        assert_ne!(lost[0].event.browser_id, lost[1].event.browser_id);
        assert_eq!(lost[1].event.browser_id, lost[2].event.browser_id);
        config.mode = Mode::Baseline;
        config.p_link_carry = 1.0;
        let baseline = simulate(&config, session(1, &events))?;
        assert_ne!(baseline[0].event.browser_id, baseline[1].event.browser_id);
        assert_ne!(baseline[1].event.browser_id, baseline[2].event.browser_id);
        assert_eq!(baseline[2].event.site, CHECKOUT_SITE);
        assert!(baseline.iter().all(|step| step.login.is_none()));
        config.p_refuse = 1.0;
        for mode in [Mode::Baseline, Mode::Fpta] {
            config.mode = mode;
            assert!(simulate(&config, session(1, &events))?.iter().all(|step| {
                step.event.browser_id.is_none()
                    && step.event.session_id.is_none()
                    && step.login.is_none()
            }));
        }
        Ok(())
    }
}
