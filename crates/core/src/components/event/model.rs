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
        if ["FBAN", "FBAV", "Instagram", "Line/", "WebView", "; wv)"]
            .iter()
            .any(|marker| ua.contains(marker))
        {
            Self::InApp
        } else if ua.contains("Edg") {
            Self::Edge
        } else if ua.contains("Firefox") || ua.contains("FxiOS") {
            Self::Firefox
        } else if ua.contains("Chrome") || ua.contains("CriOS") {
            Self::Chrome
        } else if ua.contains("Safari") {
            Self::Safari
        } else {
            Self::Other
        }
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

#[cfg(test)]
mod tests {
    use super::BrowserFamily::{self, *};

    #[test]
    fn classifies_browser_family() {
        for (ua, family) in [
            ("Chrome Safari [FBAN/FB4A]", InApp),
            ("Safari [FBAV/400]", InApp),
            ("Instagram Safari", InApp),
            ("Line/13 Safari", InApp),
            ("WebView Chrome", InApp),
            ("Android; wv) Chrome Safari", InApp),
            ("Chrome Safari Edg/120", Edge),
            ("Safari EdgiOS/120", Edge),
            ("Firefox/120", Firefox),
            ("FxiOS/120 Safari", Firefox),
            ("Chrome Safari", Chrome),
            ("CriOS/120 Safari", Chrome),
            ("Version/17 Safari", Safari),
            ("", Other),
        ] {
            assert_eq!(BrowserFamily::from_user_agent(ua), family, "{ua}");
        }
    }
}
