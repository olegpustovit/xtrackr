//! POST /e (events) and POST /i (identify), called by the snippet.
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use uuid::Uuid;
use xtrackr_core::components::event::{BrowserFamily, Event};
use xtrackr_core::components::identity::IdentityError;
use xtrackr_core::components::order::{self, OrderReport, OrderSource};

use super::auth::{ID_COOKIE, cookie};
use super::{
    ApiError, AppState, NAME_MAX, ORDER_MAX, PATH_MAX, Text, UTM_MAX, currency, identifiers,
    opt_text, parse, text,
};

const MAX_EVENTS: usize = 50;
const MAX_SKEW: TimeDelta = TimeDelta::hours(24);
const HOST_MAX: usize = 253;

#[derive(Deserialize)]
struct Batch<'a> {
    #[serde(borrow)]
    site: Text<'a>,
    #[serde(default)]
    consent: bool,
    #[serde(borrow)]
    link: Option<Text<'a>>,
    #[serde(borrow)]
    events: Vec<RawEvent<'a>>,
}

#[derive(Deserialize)]
pub struct RawEvent<'a> {
    pub id: Uuid,
    sid: Option<Uuid>,
    pub t: i64,
    #[serde(borrow)]
    n: Text<'a>,
    #[serde(borrow)]
    p: Text<'a>,
    #[serde(borrow)]
    r: Option<Text<'a>>,
    #[serde(borrow)]
    us: Option<Text<'a>>,
    #[serde(borrow)]
    um: Option<Text<'a>>,
    #[serde(borrow)]
    uc: Option<Text<'a>>,
    #[serde(borrow)]
    o: Option<Text<'a>>,
    v: Option<i64>,
    #[serde(borrow)]
    c: Option<Text<'a>>,
    /// Screen width, utm_term, utm_content: read only by the insights module.
    #[cfg(feature = "insights")]
    pub sw: Option<i64>,
    #[cfg(feature = "insights")]
    #[serde(borrow)]
    pub ut: Option<Text<'a>>,
    #[cfg(feature = "insights")]
    #[serde(borrow)]
    pub ux: Option<Text<'a>>,
}

/// Per-request values shared by every event in the batch.
struct Ctx<'s> {
    site: &'s str,
    browser: Option<Uuid>,
    family: BrowserFamily,
    now: DateTime<Utc>,
}

pub async fn events(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let batch: Batch = parse(&body)?;
    let (site, tenant) = app
        .site(&batch.site)
        .ok_or(ApiError::BadRequest("unknown site"))?;
    if batch.events.len() > MAX_EVENTS {
        return Err(ApiError::BadRequest("too many events"));
    }
    let cookie_id = cookie(&headers, ID_COOKIE).and_then(|v| Uuid::parse_str(v).ok());
    let link = batch
        .link
        .as_deref()
        .and_then(|v| Uuid::parse_str(v.trim()).ok());
    let browser = batch
        .consent
        .then(|| cookie_id.or(link).unwrap_or_else(Uuid::new_v4));
    let set_cookie = match browser {
        Some(id) => Some(
            app.id_cookie
                .set(id)
                .map_err(|e| ApiError::internal("browser cookie", e))?,
        ),
        None => cookie_id.map(|_| app.id_cookie.clear()),
    };

    let family = headers
        .get(USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map_or(BrowserFamily::Other, BrowserFamily::from_user_agent);
    let ctx = Ctx {
        site: &site,
        browser,
        family,
        now: Utc::now(),
    };
    let events = batch
        .events
        .iter()
        .map(|raw| event(raw, &ctx))
        .collect::<Result<Vec<_>, _>>()?;
    let orders: Vec<OrderReport> = events.iter().filter_map(pixel_order).collect();

    for e in events {
        // Full or closed: the client retries; client event IDs make resubmission idempotent.
        app.ingest
            .try_submit(e)
            .map_err(|_| ApiError::Unavailable)?;
    }
    #[cfg(feature = "insights")]
    crate::insights::capture(
        &app,
        tenant,
        &site,
        &headers,
        batch.consent,
        ctx.now,
        &batch.events,
    )
    .await;
    for o in &orders {
        order::record(&app.pool, o)
            .await
            .map_err(|e| ApiError::internal("record pixel order", e))?;
    }
    if let (Some(c), Some(l)) = (cookie_id, link)
        && batch.consent
        && c != l
    {
        let bg = app.clone();
        let at = ctx.now;
        app.tracker.spawn(async move {
            if let Err(e) = bg.identify(tenant, &[c, l], &[], at).await {
                tracing::error!(error = %e, "browser link merge failed");
            }
        });
    }

    let body = match browser {
        Some(id) => format!(r#"{{"b":"{id}"}}"#),
        None => r#"{"b":null}"#.to_owned(),
    };
    let mut res = (
        [
            (CONTENT_TYPE, "application/json"),
            (CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response();
    if let Some(c) = set_cookie {
        res.headers_mut().insert(SET_COOKIE, c);
    }
    Ok(res)
}

fn event(raw: &RawEvent<'_>, ctx: &Ctx<'_>) -> Result<Event, ApiError> {
    let name = text(&raw.n, NAME_MAX).ok_or(ApiError::BadRequest("event name"))?;
    let path = text(&raw.p, PATH_MAX).ok_or(ApiError::BadRequest("event path"))?;
    Ok(Event {
        client_id: raw.id,
        site: ctx.site.to_owned(),
        browser_id: ctx.browser,
        session_id: raw.sid,
        ts: timestamp(raw.t, ctx.now),
        name,
        path,
        referrer: raw.r.as_deref().and_then(|r| referrer_host(r, ctx.site)),
        utm_source: opt_text(raw.us.as_ref(), UTM_MAX),
        utm_medium: opt_text(raw.um.as_ref(), UTM_MAX),
        utm_campaign: opt_text(raw.uc.as_ref(), UTM_MAX),
        browser_family: ctx.family,
        order_id: opt_text(raw.o.as_ref(), ORDER_MAX),
        value_cents: raw.v,
        // An unusable currency is dropped rather than failing the whole batch.
        currency: raw.c.as_deref().and_then(currency),
    })
}

/// Client time, or server time when it is missing or more than 24 h off.
pub fn timestamp(ms: i64, now: DateTime<Utc>) -> DateTime<Utc> {
    match DateTime::from_timestamp_millis(ms) {
        Some(t) if (t - now).abs() <= MAX_SKEW => t,
        _ => now,
    }
}

/// Lower-case host of a referrer URL; None when unusable or equal to the site itself.
fn referrer_host(url: &str, site: &str) -> Option<String> {
    let (_, rest) = url.trim().split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.strip_prefix('[') {
        Some(v6) => &host_port[..v6.find(']')? + 2],
        None => host_port.split(':').next()?,
    };
    let host = host.trim_end_matches('.');
    let valid = !host.is_empty()
        && host.len() <= HOST_MAX
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'[' | b']' | b':')
        });
    (valid && !host.eq_ignore_ascii_case(site)).then(|| host.to_ascii_lowercase())
}

/// An "order" event with an order ID is also reported as a pixel order.
fn pixel_order(e: &Event) -> Option<OrderReport> {
    if e.name != "order" {
        return None;
    }
    Some(OrderReport {
        site: e.site.clone(),
        order_id: e.order_id.clone()?,
        source: OrderSource::Pixel,
        at: e.ts,
        browser_id: e.browser_id,
        customer_id: None,
        value_cents: e.value_cents,
        currency: e.currency.clone(),
        path: Some(e.path.clone()),
        referrer: e.referrer.clone(),
        utm_source: e.utm_source.clone(),
        utm_medium: e.utm_medium.clone(),
        utm_campaign: e.utm_campaign.clone(),
    })
}

#[derive(Deserialize)]
struct IdentifyBody<'a> {
    #[serde(borrow)]
    site: Text<'a>,
    #[serde(borrow)]
    email: Option<Text<'a>>,
    #[serde(borrow)]
    phone: Option<Text<'a>>,
}

/// Links the consented browser (xt_id cookie) to an email and/or phone. No cookie: nothing to do.
pub async fn identify(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let b: IdentifyBody = parse(&body)?;
    let (_, tenant) = app
        .site(&b.site)
        .ok_or(ApiError::BadRequest("unknown site"))?;
    let ids = identifiers(b.email.as_ref(), b.phone.as_ref())?;
    let Some(browser) = cookie(&headers, ID_COOKIE).and_then(|v| Uuid::parse_str(v).ok()) else {
        return Ok(StatusCode::NO_CONTENT);
    };
    if ids.is_empty() {
        return Ok(StatusCode::NO_CONTENT);
    }
    match app.identify(tenant, &[browser], &ids, Utc::now()).await {
        Ok(_) | Err(IdentityError::Empty) => Ok(StatusCode::NO_CONTENT),
        Err(e) => Err(ApiError::internal("identify", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(now: DateTime<Utc>) -> Ctx<'static> {
        Ctx {
            site: "example.com",
            browser: Some(Uuid::nil()),
            family: BrowserFamily::Firefox,
            now,
        }
    }

    fn parse_one(json: &str) -> Result<Event, ApiError> {
        let b: Batch = parse(json.as_bytes())?;
        event(
            &b.events[0],
            &ctx(DateTime::from_timestamp_millis(1_733_580_000_000).unwrap()),
        )
    }

    const ID: &str = "67e55044-10b1-426f-9247-bb680e5fe0c8";

    #[test]
    fn full_event_maps_and_normalises() {
        let json = format!(
            r#"{{"site":"example.com","consent":true,"link":null,"events":[{{"id":"{ID}","sid":"{ID}","t":1733580000000,
            "n":"order","p":"/checkout","r":"https://User@News.Example:8080/a?b","us":"nl","um":"","uc":"x",
            "o":"A-1","v":1999,"c":"eur","extra":1}}]}}"#
        );
        let e = parse_one(&json).unwrap();
        assert_eq!(e.client_id.to_string(), ID);
        assert_eq!(e.session_id, Some(e.client_id));
        assert_eq!(e.ts.timestamp_millis(), 1_733_580_000_000);
        assert_eq!((e.name.as_str(), e.path.as_str()), ("order", "/checkout"));
        assert_eq!(e.referrer.as_deref(), Some("news.example"));
        assert_eq!(
            (
                e.utm_source.as_deref(),
                e.utm_medium.as_deref(),
                e.utm_campaign.as_deref()
            ),
            (Some("nl"), None, Some("x"))
        );
        assert_eq!(
            (e.order_id.as_deref(), e.value_cents, e.currency.as_deref()),
            (Some("A-1"), Some(1999), Some("EUR"))
        );
        assert_eq!(
            (e.site.as_str(), e.browser_id, e.browser_family),
            ("example.com", Some(Uuid::nil()), BrowserFamily::Firefox)
        );
        let o = pixel_order(&e).unwrap();
        assert_eq!(
            (o.order_id.as_str(), o.source, o.path.as_deref()),
            ("A-1", OrderSource::Pixel, Some("/checkout"))
        );
    }

    #[test]
    fn minimal_event_and_limits() {
        let long = "x".repeat(600);
        let json = format!(
            r#"{{"site":"example.com","events":[{{"id":"{ID}","t":0,"n":"{long}","p":"/{long}","us":"{long}","o":"{long}","c":"EURO"}}]}}"#
        );
        let e = parse_one(&json).unwrap();
        assert_eq!(
            (
                e.name.len(),
                e.path.len(),
                e.utm_source.as_ref().unwrap().len(),
                e.order_id.as_ref().unwrap().len()
            ),
            (64, 512, 128, 128)
        );
        assert_eq!(e.currency, None);
        assert_eq!(e.session_id, None);
        // t far in the past is clamped to now.
        assert_eq!(e.ts.timestamp_millis(), 1_733_580_000_000);
        assert!(pixel_order(&e).is_none(), "only events named order");
    }

    #[test]
    fn invalid_input_is_rejected() {
        for bad in [
            r#"{"site":"example.com","events":[{"id":"nope","t":0,"n":"a","p":"/"}]}"#.to_owned(),
            format!(r#"{{"site":"example.com","events":[{{"id":"{ID}","t":0,"n":" ","p":"/"}}]}}"#),
            format!(r#"{{"site":"example.com","events":[{{"id":"{ID}","t":0,"n":"a"}}]}}"#),
            format!(
                r#"{{"site":"example.com","events":[{{"id":"{ID}","t":"x","n":"a","p":"/"}}]}}"#
            ),
        ] {
            assert!(
                matches!(parse_one(&bad), Err(ApiError::BadRequest(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn timestamps_within_a_day_are_kept() {
        let now = DateTime::from_timestamp_millis(1_000_000_000_000).unwrap();
        let ms = now.timestamp_millis();
        assert_eq!(
            timestamp(ms - 3_600_000, now).timestamp_millis(),
            ms - 3_600_000
        );
        assert_eq!(timestamp(ms + 86_400_000, now), now + MAX_SKEW);
        assert_eq!(timestamp(ms + 86_400_001, now), now);
        assert_eq!(timestamp(i64::MAX, now), now);
    }

    #[test]
    fn referrer_reduced_to_host() {
        let r = |u: &str| referrer_host(u, "example.com");
        assert_eq!(
            r("https://www.Google.com/search?q=1").as_deref(),
            Some("www.google.com")
        );
        assert_eq!(r("http://a.b:81").as_deref(), Some("a.b"));
        assert_eq!(r("https://u:p@host.io#x").as_deref(), Some("host.io"));
        assert_eq!(r("http://[::1]:8080/").as_deref(), Some("[::1]"));
        assert_eq!(r("android-app://com.app/").as_deref(), Some("com.app"));
        assert_eq!(r("https://EXAMPLE.com./x"), None);
        assert_eq!(r(""), None);
        assert_eq!(r("no-scheme.com/x"), None);
        assert_eq!(r("https:///path"), None);
        assert_eq!(r("https://bad host/"), None);
    }

    #[test]
    fn identify_body_parses() {
        let b: IdentifyBody = parse(br#"{"site":"example.com","email":"a@b.c"}"#).unwrap();
        assert_eq!(
            identifiers(b.email.as_ref(), b.phone.as_ref())
                .unwrap()
                .len(),
            1
        );
    }
}
