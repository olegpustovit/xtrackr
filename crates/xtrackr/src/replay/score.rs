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
    pub adblock: bool,
}

/// The identity columns of a stored event or order row.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Seen {
    pub browser: Option<Uuid>,
    pub customer: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Customer(i64),
    Browser(Uuid),
}

impl Seen {
    /// The server's attribution key: the customer when resolved, else the browser.
    fn key(self) -> Option<Key> {
        self.customer
            .map(Key::Customer)
            .or(self.browser.map(Key::Browser))
    }

    fn matches(self, key: Key) -> bool {
        match key {
            Key::Customer(customer) => self.customer == Some(customer),
            Key::Browser(browser) => self.browser == Some(browser),
        }
    }

    pub fn identified(self) -> bool {
        self.key().is_some()
    }
}

#[derive(Default)]
pub(super) struct Observed {
    /// Keyed by the world client ID.
    pub events: HashMap<Uuid, Seen>,
    pub orders: HashMap<String, Seen>,
}

#[derive(Debug, PartialEq, Eq)]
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
) -> Outcome {
    let since = window_ms.map_or(i64::MIN, |window| purchase.ts.saturating_sub(window));
    let in_window = |event: &&TruthEvent| event.ts >= since && event.ts < purchase.ts;
    let Some(target) = events
        .iter()
        .filter(in_window)
        .find(|event| event.user == purchase.user)
    else {
        return Outcome::NoPrior;
    };
    let Some(key) = observed
        .orders
        .get(&purchase.order_id)
        .and_then(|seen| seen.key())
    else {
        return Outcome::Unlinked;
    };
    let mut linked = events.iter().filter(in_window).filter(|event| {
        observed
            .events
            .get(&event.client_id)
            .is_some_and(|seen| seen.matches(key))
    });
    let Some(first) = linked.next() else {
        return Outcome::Unlinked;
    };
    if !purchase.consent {
        Outcome::ConsentViolation
    } else if first.client_id == target.client_id {
        Outcome::Correct {
            mixed_history: linked.any(|event| event.user != purchase.user),
        }
    } else if first.user != purchase.user {
        Outcome::WrongOtherUser
    } else {
        Outcome::WrongFirstEvent
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Tally {
    pub purchases: u64,
    pub no_prior: u64,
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
}

impl Tally {
    pub const COLUMNS: [&str; 14] = [
        "purchases",
        "no_prior",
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

    pub fn values(&self) -> [u64; 14] {
        [
            self.purchases,
            self.no_prior,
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

    pub fn add(&mut self, purchase: &TruthPurchase, outcome: &Outcome) {
        self.purchases += 1;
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
    fn correct_and_windows() {
        let events = fixture();
        let purchase = buy(1, 30 * DAY);
        let mut observed = Observed::default();
        for n in [1, 2] {
            observed.events.insert(id(n), customer(7));
        }
        observed.orders.insert("o1".into(), customer(7));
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
        observed.orders.insert("o1".into(), browser(2));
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
        observed.orders.insert("o1".into(), customer(7));
        observed.orders.insert("o2".into(), customer(7));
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
        observed.orders.insert("o1".into(), Seen::default());
        assert_eq!(
            score(&events, &purchase, &observed, None),
            Outcome::Unlinked
        );
        observed.orders.insert("o1".into(), browser(9));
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
        observed.orders.insert("o1".into(), Seen::default());
        assert_eq!(score(&events, &refused, &observed, None), Outcome::Unlinked);
        observed.events.insert(id(3), browser(3));
        observed.orders.insert("o1".into(), browser(3));
        let outcome = score(&events, &refused, &observed, None);
        assert_eq!(outcome, Outcome::ConsentViolation);
        let mut tally = Tally::default();
        tally.add(&refused, &outcome);
        refused.adblock = true;
        tally.add(&refused, &Outcome::Unlinked);
        tally.add(&refused, &Outcome::NoPrior);
        assert_eq!(
            tally,
            Tally {
                purchases: 3,
                no_prior: 1,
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
