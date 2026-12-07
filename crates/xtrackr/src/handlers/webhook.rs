//! POST /webhook/order: the shop back end reports an order.
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use xtrackr_core::components::identity::IdentityError;
use xtrackr_core::components::order::{self, OrderReport, OrderSource};

use super::{ApiError, AppState, ORDER_MAX, Text, currency, identifiers, parse, text};

#[derive(Deserialize)]
struct OrderBody<'a> {
    #[serde(borrow)]
    site: Text<'a>,
    #[serde(borrow)]
    order_id: Text<'a>,
    value_cents: Option<i64>,
    #[serde(borrow)]
    currency: Option<Text<'a>>,
    #[serde(borrow)]
    email: Option<Text<'a>>,
    #[serde(borrow)]
    phone: Option<Text<'a>>,
    at: Option<DateTime<Utc>>,
}

pub async fn order(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    if !app.keys.webhook_enabled() {
        return Err(ApiError::NotFound);
    }
    if !app.keys.webhook_ok(&headers) {
        return Err(ApiError::Unauthorized);
    }
    let b: OrderBody = parse(&body)?;
    let report = report(&b, |s| app.site(s))?;
    let ids = identifiers(b.email.as_ref(), b.phone.as_ref())?;
    let customer_id = if ids.is_empty() {
        None
    } else {
        match app.identity.identify(&[], &ids, report.at).await {
            Ok(r) => Some(r.customer_id),
            Err(IdentityError::Empty) => None,
            Err(e) => return Err(ApiError::internal("identify order customer", e)),
        }
    };
    order::record(
        &app.pool,
        &OrderReport {
            customer_id,
            ..report
        },
    )
    .await
    .map_err(|e| ApiError::internal("record webhook order", e))?;
    Ok(StatusCode::NO_CONTENT)
}

fn report<'s>(
    b: &OrderBody<'_>,
    site: impl Fn(&str) -> Option<&'s str>,
) -> Result<OrderReport, ApiError> {
    let site = site(&b.site).ok_or(ApiError::BadRequest("unknown site"))?;
    let order_id = text(&b.order_id, ORDER_MAX).ok_or(ApiError::BadRequest("order_id"))?;
    let currency = match b.currency.as_deref() {
        None => None,
        Some(c) => Some(currency(c).ok_or(ApiError::BadRequest("currency"))?),
    };
    Ok(OrderReport {
        site: site.to_owned(),
        order_id,
        source: OrderSource::Webhook,
        at: b.at.unwrap_or_else(Utc::now),
        browser_id: None,
        customer_id: None,
        value_cents: b.value_cents,
        currency,
        path: None,
        referrer: None,
        utm_source: None,
        utm_medium: None,
        utm_campaign: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(json: &str) -> Result<OrderReport, ApiError> {
        let b: OrderBody = parse(json.as_bytes())?;
        report(&b, |s| (s == "example.com").then_some("example.com"))
    }

    #[test]
    fn maps_webhook_body() {
        let r = run(r#"{"site":"example.com","order_id":" A-1 ","value_cents":1999,"currency":"usd","at":"2026-12-01T10:00:00Z"}"#).unwrap();
        assert_eq!(
            (r.order_id.as_str(), r.value_cents, r.currency.as_deref()),
            ("A-1", Some(1999), Some("USD"))
        );
        assert_eq!(r.at.to_rfc3339(), "2026-12-01T10:00:00+00:00");
        assert_eq!(r.source, OrderSource::Webhook);
        assert!(
            run(r#"{"site":"example.com","order_id":"A"}"#)
                .unwrap()
                .currency
                .is_none()
        );
    }

    #[test]
    fn rejects_bad_webhook_bodies() {
        for bad in [
            r#"{"site":"other.com","order_id":"A"}"#,
            r#"{"site":"example.com","order_id":""}"#,
            r#"{"site":"example.com","order_id":"A","currency":"EURO"}"#,
            r#"{"site":"example.com","order_id":"A","at":"yesterday"}"#,
            r#"{"site":"example.com"}"#,
        ] {
            assert!(matches!(run(bad), Err(ApiError::BadRequest(_))), "{bad}");
        }
    }
}
