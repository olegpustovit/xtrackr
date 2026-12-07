use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Coarse browser family, stored as a smallint. Never the raw user agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i16)]
pub enum BrowserFamily {
    Other = 0,
    Chrome = 1,
    Safari = 2,
    Firefox = 3,
    Edge = 4,
    InApp = 5,
}

impl BrowserFamily {
    /// Classify a User-Agent header. Only the family survives.
    pub fn from_user_agent(ua: &str) -> Self {
        todo!("{ua}")
    }
    pub fn code(self) -> i16 {
        self as i16
    }
}

/// One tracked event, already validated. `client_id` is the client-generated event ID
/// used for deduplication.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub client_id: Uuid,
    pub site: String,
    pub browser_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub ts: DateTime<Utc>,
    pub name: String,
    pub path: String,
    pub referrer: Option<String>,
    pub utm_source: Option<String>,
    pub utm_medium: Option<String>,
    pub utm_campaign: Option<String>,
    pub browser_family: BrowserFamily,
    pub order_id: Option<String>,
    pub value_cents: Option<i64>,
    pub currency: Option<String>,
}
