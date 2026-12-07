//! The oracle and the scorer. Pure: truth comes from the world, observations from the database.
use std::collections::HashMap;

use uuid::Uuid;

/// One input event as it happened. `user` is the OTTO session, which the arms never see.
pub(super) struct TruthEvent {
    pub client_id: Uuid,
    pub user: i64,
    pub ts: i64,
}

pub(super) struct TruthPurchase {
    pub order_id: String,
    pub user: i64,
    pub ts: i64,
    pub consent: bool,
    pub exposure: [bool; 5],
    pub adblock: bool,
}

/// The identity columns of a stored event or order row.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Seen {
    pub browser: Option<Uuid>,
    pub customer: Option<i64>,
}

impl Seen {
    fn matches(self, order: Self) -> bool {
        (order.browser.is_some() && self.browser == order.browser)
            || (order.customer.is_some() && self.customer == order.customer)
    }

    pub fn identified(self) -> bool {
        self.browser.is_some() || self.customer.is_some()
    }
}

#[derive(Default)]
pub(super) struct RecordedOrder {
    pub identity: Seen,
    pub ts: i64,
    pub value_cents: Option<i64>,
    pub currency: Option<String>,
}

impl RecordedOrder {
    pub fn fields_correct(&self, purchase: &TruthPurchase) -> bool {
        self.ts == purchase.ts && self.value_cents.is_none() && self.currency.is_none()
    }
}

#[derive(Default)]
pub(super) struct Observed {
    /// Keyed by the world client ID.
    pub events: HashMap<Uuid, Seen>,
    pub orders: HashMap<String, RecordedOrder>,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Outcome {
    /// The user has no event in the window before the purchase: not eligible.
    NoPrior,
    Correct {
        mixed_history: bool,
    },
    WrongOtherUser,
    WrongFirstEvent,
    Unlinked,
    /// The purchaser refused consent and the purchase is linked anyway.
    ConsentViolation,
}

/// `events` holds every event of the purchaser's group in time order (ties: input order).
/// `window_ms` None is unbounded.
pub(super) fn score(
    events: &[TruthEvent],
    purchase: &TruthPurchase,
    observed: &Observed,
    window_ms: Option<i64>,
) -> (Outcome, bool) {
    let since = window_ms.map_or(i64::MIN, |window| purchase.ts.saturating_sub(window));
    let in_window = |event: &&TruthEvent| event.ts >= since && event.ts < purchase.ts;
    let target = events
        .iter()
        .filter(in_window)
        .find(|event| event.user == purchase.user);
    let order = observed.orders.get(&purchase.order_id);
    let mut linked = events.iter().filter(in_window).filter(|event| {
        order.is_some_and(|order| {
            observed
                .events
                .get(&event.client_id)
                .is_some_and(|seen| seen.matches(order.identity))
        })
    });
    let first = linked.next();
    let outcome = match (target, first) {
        (None, _) => Outcome::NoPrior,
        (_, None) => Outcome::Unlinked,
        (_, Some(_)) if !purchase.consent => Outcome::ConsentViolation,
        (Some(target), Some(first)) if first.client_id == target.client_id => Outcome::Correct {
            mixed_history: linked.any(|event| event.user != purchase.user),
        },
        (_, Some(first)) if first.user != purchase.user => Outcome::WrongOtherUser,
        _ => Outcome::WrongFirstEvent,
    };
    (outcome, first.is_some())
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Tally {
    pub purchases: u64,
    pub no_prior: u64,
    pub recorded_with_attribution: u64,
    pub eligible: u64,
    pub correct: u64,
    pub correct_mixed_history: u64,
    pub wrong_other_user: u64,
    pub wrong_first_event: u64,
    pub unlinked: u64,
    pub consent_violation: u64,
    pub adblock_eligible: u64,
    pub adblock_correct: u64,
    pub adblock_wrong: u64,
    pub adblock_unlinked: u64,
    pub exposed: [u64; 5],
    pub exposed_wrong: [u64; 5],
}

impl Tally {
    pub const COLUMNS: [&str; 15] = [
        "purchases",
        "no_prior",
        "recorded_with_attribution",
        "eligible",
        "correct",
        "correct_mixed_history",
        "wrong",
        "wrong_other_user",
        "wrong_first_event",
        "unlinked",
        "consent_violation",
        "adblock_eligible",
        "adblock_correct",
        "adblock_wrong",
        "adblock_unlinked",
    ];

    pub fn values(&self) -> [u64; 15] {
        [
            self.purchases,
            self.no_prior,
            self.recorded_with_attribution,
            self.eligible,
            self.correct,
            self.correct_mixed_history,
            self.wrong(),
            self.wrong_other_user,
            self.wrong_first_event,
            self.unlinked,
            self.consent_violation,
            self.adblock_eligible,
            self.adblock_correct,
            self.adblock_wrong,
            self.adblock_unlinked,
        ]
    }

    pub fn wrong(&self) -> u64 {
        self.wrong_other_user + self.wrong_first_event
    }

    pub fn add(&mut self, purchase: &TruthPurchase, outcome: &Outcome, attributed: bool) {
        self.purchases += 1;
        self.recorded_with_attribution += u64::from(attributed);
        for (i, exposed) in purchase.exposure.into_iter().enumerate() {
            self.exposed[i] += u64::from(exposed);
            self.exposed_wrong[i] += u64::from(
                exposed && matches!(outcome, Outcome::WrongOtherUser | Outcome::WrongFirstEvent),
            );
        }
        if *outcome == Outcome::NoPrior {
            self.no_prior += 1;
            return;
        }
        self.eligible += 1;
        self.adblock_eligible += u64::from(purchase.adblock);
        match outcome {
            Outcome::NoPrior => {}
            Outcome::Correct { mixed_history } => {
                self.correct += 1;
                self.correct_mixed_history += u64::from(*mixed_history);
                self.adblock_correct += u64::from(purchase.adblock);
            }
            Outcome::WrongOtherUser | Outcome::WrongFirstEvent => {
                if *outcome == Outcome::WrongOtherUser {
                    self.wrong_other_user += 1;
                } else {
                    self.wrong_first_event += 1;
                }
                self.adblock_wrong += u64::from(purchase.adblock);
            }
            Outcome::Unlinked => {
                self.unlinked += 1;
                self.adblock_unlinked += u64::from(purchase.adblock);
            }
            Outcome::ConsentViolation => self.consent_violation += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(
        events: &[TruthEvent],
        purchase: &TruthPurchase,
        observed: &Observed,
        window: Option<i64>,
    ) -> Outcome {
        super::score(events, purchase, observed, window).0
    }

    impl From<Seen> for RecordedOrder {
        fn from(identity: Seen) -> Self {
            Self {
                identity,
                ..Self::default()
            }
        }
    }

    const DAY: i64 = 86_400_000;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn ev(n: u128, user: i64, ts: i64) -> TruthEvent {
        TruthEvent {
            client_id: id(n),
            user,
            ts,
        }
    }

    fn buy(user: i64, ts: i64) -> TruthPurchase {
        TruthPurchase {
            order_id: format!("o{user}"),
            user,
            ts,
            consent: true,
            exposure: [false; 5],
            adblock: false,
        }
    }

    fn browser(n: u128) -> Seen {
        Seen {
            browser: Some(id(1000 + n)),
            customer: None,
        }
    }

    fn customer(n: i64) -> Seen {
        Seen {
            browser: None,
            customer: Some(n),
        }
    }

    /// User 1: events 1 (day 0), 2 (day 20), purchase on day 30.
    /// User 2: event 3 (day 25), purchase on day 26.
    fn fixture() -> Vec<TruthEvent> {
        vec![ev(1, 1, 0), ev(2, 1, 20 * DAY), ev(3, 2, 25 * DAY)]
    }

    #[test]
    fn browser_and_customer_histories_both_contribute() {
        let events = fixture();
        let purchase = buy(1, 30 * DAY);
        let mut observed = Observed::default();
        observed.orders.insert(
            "o1".into(),
            Seen {
                browser: browser(1).browser,
                customer: Some(7),
            }
            .into(),
        );
        observed.events.insert(id(1), browser(1));
        observed.events.insert(id(2), customer(7));
        let correct = Outcome::Correct {
            mixed_history: false,
        };
        assert_eq!(score(&events, &purchase, &observed, None), correct);
        observed.events.insert(id(1), customer(7));
        observed.events.insert(id(2), browser(1));
        assert_eq!(score(&events, &purchase, &observed, None), correct);
    }

    #[test]
    fn attribution_and_correct_fields_are_independent_coverage() {
        let events = fixture();
        let purchase = buy(1, 30 * DAY);
        let mut observed = Observed::default();
        observed.orders.insert(
            "o1".into(),
            RecordedOrder {
                identity: browser(1),
                ts: purchase.ts,
                ..RecordedOrder::default()
            },
        );
        assert!(observed.orders["o1"].fields_correct(&purchase));
        assert_eq!(
            super::score(&events, &purchase, &observed, None),
            (Outcome::Unlinked, false)
        );
        observed.events.insert(id(3), browser(1));
        observed.orders.get_mut("o1").unwrap().ts += 1;
        assert!(!observed.orders["o1"].fields_correct(&purchase));
        let (outcome, attributed) = super::score(&events, &purchase, &observed, Some(7 * DAY));
        assert_eq!(outcome, Outcome::NoPrior);
        let mut tally = Tally::default();
        tally.add(&purchase, &outcome, attributed);
        assert_eq!(tally.recorded_with_attribution, 1);
        assert_eq!(tally.eligible, 0);
    }

    #[test]
    fn correct_and_windows() {
        let events = fixture();
        let purchase = buy(1, 30 * DAY);
        let mut observed = Observed::default();
        for n in [1, 2] {
            observed.events.insert(id(n), customer(7));
        }
        observed.orders.insert("o1".into(), customer(7).into());
        let correct = Outcome::Correct {
            mixed_history: false,
        };
        assert_eq!(score(&events, &purchase, &observed, None), correct);
        // A 28-day window starts after event 1: event 2 is the target. A 7-day window has none.
        assert_eq!(
            score(&events, &purchase, &observed, Some(28 * DAY)),
            correct
        );
        assert_eq!(
            score(&events, &purchase, &observed, Some(7 * DAY)),
            Outcome::NoPrior
        );
        assert_eq!(
            score(&events, &buy(1, 0), &observed, None),
            Outcome::NoPrior
        );
    }

    #[test]
    fn truncated_history_is_the_wrong_first_event() {
        let events = fixture();
        let mut observed = Observed::default();
        observed.events.insert(id(1), browser(1));
        observed.events.insert(id(2), browser(2));
        observed.orders.insert("o1".into(), browser(2).into());
        assert_eq!(
            score(&events, &buy(1, 30 * DAY), &observed, None),
            Outcome::WrongFirstEvent
        );
    }

    /// A shared email merged user 2 into user 1's customer. User 2's purchase is linked to
    /// user 1's first event: WRONG. User 1's purchase is still correct, with a mixed history.
    #[test]
    fn merged_identity_gives_a_wrong_link() {
        let events = fixture();
        let mut observed = Observed::default();
        for n in [1, 2, 3] {
            observed.events.insert(id(n), customer(7));
        }
        observed.orders.insert("o1".into(), customer(7).into());
        observed.orders.insert("o2".into(), customer(7).into());
        assert_eq!(
            score(&events, &buy(2, 26 * DAY), &observed, None),
            Outcome::WrongOtherUser
        );
        assert_eq!(
            score(&events, &buy(1, 30 * DAY), &observed, None),
            Outcome::Correct {
                mixed_history: true
            }
        );
        // Inside a 3-day window user 2's own event comes first again.
        assert_eq!(
            score(&events, &buy(2, 26 * DAY), &observed, Some(3 * DAY)),
            Outcome::Correct {
                mixed_history: false
            }
        );
    }

    #[test]
    fn unlinked_cases() {
        let events = fixture();
        let purchase = buy(1, 30 * DAY);
        let mut observed = Observed::default();
        assert_eq!(
            score(&events, &purchase, &observed, None),
            Outcome::Unlinked
        );
        observed.orders.insert("o1".into(), Seen::default().into());
        assert_eq!(
            score(&events, &purchase, &observed, None),
            Outcome::Unlinked
        );
        observed.orders.insert("o1".into(), browser(9).into());
        observed.events.insert(id(1), Seen::default());
        assert_eq!(
            score(&events, &purchase, &observed, None),
            Outcome::Unlinked
        );
    }

    #[test]
    fn any_link_for_a_refusing_user_is_a_consent_violation() {
        let events = fixture();
        let mut refused = buy(1, 30 * DAY);
        refused.consent = false;
        let mut observed = Observed::default();
        observed.events.insert(id(2), Seen::default());
        observed.orders.insert("o1".into(), Seen::default().into());
        assert_eq!(score(&events, &refused, &observed, None), Outcome::Unlinked);
        observed.events.insert(id(3), browser(3));
        observed.orders.insert("o1".into(), browser(3).into());
        let outcome = score(&events, &refused, &observed, None);
        assert_eq!(outcome, Outcome::ConsentViolation);
        let mut tally = Tally::default();
        tally.add(&refused, &outcome, true);
        refused.adblock = true;
        tally.add(&refused, &Outcome::Unlinked, false);
        tally.add(&refused, &Outcome::NoPrior, false);
        assert_eq!(
            tally,
            Tally {
                purchases: 3,
                no_prior: 1,
                recorded_with_attribution: 1,
                eligible: 2,
                unlinked: 1,
                consent_violation: 1,
                adblock_eligible: 1,
                adblock_unlinked: 1,
                ..Tally::default()
            }
        );
    }
}
