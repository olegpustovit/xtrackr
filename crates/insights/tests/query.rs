//! Query engine, funnel, realtime and the event grid against a small fixture in real PostgreSQL.
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;
use xtrackr_insights::query::{self, Filter, Funnel, Query};

const SITE: &str = "a.test";
const A: u128 = 0xa;
const B: u128 = 0xb;

struct Ctx {
    country: &'static str,
    city: &'static str,
    os: i16,
    device: i16,
    browser: i16,
    ver: i16,
    screen: i16,
    ip: Option<&'static str>,
}

const DE: Ctx = Ctx {
    country: "DE",
    city: "Berlin",
    os: 1,
    device: 0,
    browser: 1,
    ver: 120,
    screen: 1280,
    ip: Some("203.0.113.7"),
};
const US: Ctx = Ctx {
    country: "US",
    city: "Boston",
    os: 3,
    device: 1,
    browser: 2,
    ver: 17,
    screen: 390,
    ip: None,
};

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

#[allow(clippy::too_many_arguments)]
async fn ev(
    pool: &PgPool,
    id: i64,
    ts: &str,
    name: &str,
    path: &str,
    visitor: Option<(u128, u128)>,
    referrer: Option<&str>,
    value: Option<i64>,
    ctx: Option<&Ctx>,
) {
    let client = Uuid::from_u128(1000 + id as u128);
    sqlx::query(
        "INSERT INTO events (id, client_id, site, browser_id, session_id, ts, name, path, referrer, browser_family, value_cents)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 0, $10)",
    )
    .bind(id)
    .bind(client)
    .bind(SITE)
    .bind(visitor.map(|(b, _)| Uuid::from_u128(b)))
    .bind(visitor.map(|(_, s)| Uuid::from_u128(s)))
    .bind(t(ts))
    .bind(name)
    .bind(path)
    .bind(referrer)
    .bind(value)
    .execute(pool)
    .await
    .unwrap();
    if let Some(c) = ctx {
        sqlx::query(
            "INSERT INTO event_context (client_id, site, ts, ip, country, region, city, os, device, browser, browser_ver, screen_w, language)
             VALUES ($1, $2, $3, $4::inet, $5, 'R', $6, $7, $8, $9, $10, $11, 'en')",
        )
        .bind(client)
        .bind(SITE)
        .bind(t(ts))
        .bind(c.ip)
        .bind(c.country)
        .bind(c.city)
        .bind(c.os)
        .bind(c.device)
        .bind(c.browser)
        .bind(c.ver)
        .bind(c.screen)
        .execute(pool)
        .await
        .unwrap();
    }
}

/// Visitor A: one session with a signup and an order. Visitor B: a bounce on day 1, two pages on day 2.
/// Plus one cookieless pageview without context.
async fn fixture(pool: &PgPool) {
    xtrackr_insights::migrate(pool).await.unwrap();
    let (a, b1, b2) = (Some((A, 0xa1)), Some((B, 0xb1)), Some((B, 0xb2)));
    let g = Some("google.com");
    ev(
        pool,
        1,
        "2026-12-01T10:00:00Z",
        "pageview",
        "/home",
        a,
        g,
        None,
        Some(&DE),
    )
    .await;
    ev(
        pool,
        2,
        "2026-12-01T10:01:00Z",
        "pageview",
        "/pricing",
        a,
        None,
        None,
        Some(&DE),
    )
    .await;
    ev(
        pool,
        3,
        "2026-12-01T10:05:00Z",
        "signup",
        "/pricing",
        a,
        None,
        None,
        Some(&DE),
    )
    .await;
    ev(
        pool,
        4,
        "2026-12-01T10:06:00Z",
        "pageview",
        "/checkout",
        a,
        None,
        None,
        Some(&DE),
    )
    .await;
    ev(
        pool,
        5,
        "2026-12-01T10:07:00Z",
        "order",
        "/checkout",
        a,
        None,
        Some(4250),
        Some(&DE),
    )
    .await;
    ev(
        pool,
        6,
        "2026-12-01T11:00:00Z",
        "pageview",
        "/pricing",
        b1,
        g,
        None,
        Some(&US),
    )
    .await;
    ev(
        pool,
        7,
        "2026-12-02T09:00:00Z",
        "pageview",
        "/home",
        b2,
        None,
        None,
        Some(&US),
    )
    .await;
    ev(
        pool,
        8,
        "2026-12-02T09:10:00Z",
        "pageview",
        "/pricing",
        b2,
        None,
        None,
        Some(&US),
    )
    .await;
    ev(
        pool,
        9,
        "2026-12-02T12:00:00Z",
        "pageview",
        "/home",
        None,
        None,
        None,
        None,
    )
    .await;
}

fn q(body: Value) -> Query {
    let mut base =
        json!({"site": SITE, "from": "2026-12-01T00:00:00Z", "to": "2026-12-03T00:00:00Z"});
    base.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    serde_json::from_value(base).unwrap()
}

async fn run(pool: &PgPool, body: Value) -> Value {
    serde_json::to_value(query::run(pool, &q(body)).await.unwrap()).unwrap()
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn event_and_conversion_metrics(pool: PgPool) {
    fixture(&pool).await;
    let r = run(
        &pool,
        json!({"metrics": ["visitors", "pageviews", "events", "conversions", "revenue_cents"]}),
    )
    .await;
    assert_eq!(r["rows"], json!([[2, 7, 9, 1, 4250]]));
    assert_eq!(r["totals"], r["rows"][0]);
    assert_eq!(r["total_rows"], 1);
    assert_eq!(
        r["columns"][0],
        json!({"name": "visitors", "kind": "metric", "type": "int"})
    );

    // Ties on the sort column fall back to the dimension; offset and limit page the groups.
    let r = run(
        &pool,
        json!({"metrics": ["pageviews"], "dimensions": ["page"], "limit": 1, "offset": 1}),
    )
    .await;
    assert_eq!(r["rows"], json!([["/pricing", 3]]));
    assert_eq!(
        (r["total_rows"].clone(), r["totals"].clone()),
        (json!(3), json!([null, 7]))
    );
    let r = run(&pool, json!({"metrics": ["pageviews"], "dimensions": ["page"], "sort": {"by": "page", "desc": false}})).await;
    assert_eq!(
        r["rows"],
        json!([["/checkout", 1], ["/home", 3], ["/pricing", 3]])
    );

    // No rows in range: empty rows, zero totals.
    let mut empty = q(json!({"metrics": ["visitors", "bounce_rate"], "dimensions": ["page"]}));
    empty.from = t("2026-11-01T00:00:00Z");
    empty.to = t("2026-11-02T00:00:00Z");
    let r = serde_json::to_value(query::run(&pool, &empty).await.unwrap()).unwrap();
    assert_eq!(
        (r["rows"].clone(), r["total_rows"].clone()),
        (json!([]), json!(0))
    );
    assert_eq!(r["totals"], json!([null, 0, 0]));
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn session_metrics_take_the_first_event(pool: PgPool) {
    fixture(&pool).await;
    let all = [
        "sessions",
        "bounce_rate",
        "avg_session_seconds",
        "pages_per_session",
    ];
    let r = run(&pool, json!({"metrics": all})).await;
    assert_eq!(r["rows"], json!([[3, 0.3333, 340.0, 2.0]]));
    // B's day-1 session starts in the US; DE has A's session only.
    let r = run(&pool, json!({"metrics": ["sessions", "pageviews"], "dimensions": ["country"], "sort": {"by": "country", "desc": false}})).await;
    assert_eq!(r["rows"], json!([["DE", 1, 3], ["US", 2, 3], [null, 0, 1]]));
    let r = run(
        &pool,
        json!({"metrics": ["sessions", "bounce_rate"], "dimensions": ["entry_page", "exit_page"]}),
    )
    .await;
    assert_eq!(
        r["rows"],
        json!([
            ["/home", "/checkout", 1, 0.0],
            ["/home", "/pricing", 1, 0.0],
            ["/pricing", "/pricing", 1, 1.0],
            ["/home", "/home", 0, 0]
        ])
    );
    // A filter keeps whole sessions: a session counts when its first event matches.
    let r = run(&pool, json!({"metrics": ["sessions", "pages_per_session"], "filters": [{"dim": "page", "op": "eq", "value": "/home"}]})).await;
    assert_eq!(r["rows"], json!([[2, 2.5]]));
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn context_dimensions_and_filters(pool: PgPool) {
    fixture(&pool).await;
    let r = run(
        &pool,
        json!({"metrics": ["pageviews"], "dimensions": ["os", "device", "browser_version"]}),
    )
    .await;
    assert_eq!(
        r["rows"],
        json!([
            ["iOS", "Mobile", "Safari 17", 3],
            ["Windows", "Desktop", "Chrome 120", 3],
            [null, null, null, 1]
        ])
    );
    let r = run(
        &pool,
        json!({"metrics": ["events"], "dimensions": ["ip", "screen", "city"]}),
    )
    .await;
    assert_eq!(
        r["rows"],
        json!([
            ["203.0.113.7", "1200+", "Berlin", 5],
            [null, "<576", "Boston", 3],
            [null, null, null, 1]
        ])
    );

    let cases = [
        (
            json!({"dim": "device", "op": "eq", "value": "Mobile"}),
            json!([[1, 3]]),
        ),
        (
            json!({"dim": "device", "op": "neq", "value": "Mobile"}),
            json!([[1, 4]]),
        ),
        (
            json!({"dim": "page", "op": "contains", "value": "PRIC"}),
            json!([[2, 3]]),
        ),
        (
            json!({"dim": "page", "op": "not_contains", "value": "pric"}),
            json!([[2, 4]]),
        ),
        (
            json!({"dim": "country", "op": "in", "value": ["DE", "FR"]}),
            json!([[1, 3]]),
        ),
        (
            json!({"dim": "hour", "op": "gt", "value": 10}),
            json!([[1, 2]]),
        ),
        (
            json!({"dim": "hour", "op": "lt", "value": "10"}),
            json!([[1, 2]]),
        ),
        (
            json!({"dim": "weekday", "op": "eq", "value": 3}),
            json!([[1, 3]]),
        ),
    ];
    for (filter, want) in cases {
        let r = run(
            &pool,
            json!({"metrics": ["visitors", "pageviews"], "filters": [filter.clone()]}),
        )
        .await;
        assert_eq!(r["rows"], want, "{filter}");
    }
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn time_buckets_and_csv(pool: PgPool) {
    fixture(&pool).await;
    let r = run(
        &pool,
        json!({"metrics": ["pageviews"], "granularity": "day"}),
    )
    .await;
    assert_eq!(
        r["rows"],
        json!([["2026-12-01T00:00:00Z", 4], ["2026-12-02T00:00:00Z", 3]])
    );
    assert_eq!(
        r["columns"][0],
        json!({"name": "time", "kind": "dimension", "type": "time"})
    );
    let r = run(
        &pool,
        json!({"metrics": ["pageviews"], "granularity": "week", "dimensions": ["referrer"]}),
    )
    .await;
    assert_eq!(
        r["rows"],
        json!([
            ["2026-11-30T00:00:00Z", "google.com", 2],
            ["2026-11-30T00:00:00Z", null, 5]
        ])
    );
    let csv = query::csv(
        &pool,
        &q(json!({"metrics": ["pageviews", "bounce_rate"], "dimensions": ["page"]})),
    )
    .await
    .unwrap();
    assert_eq!(
        csv,
        "page,pageviews,bounce_rate\n/home,3,0.0\n/pricing,3,1.0\n/checkout,1,0\n"
    );
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn funnel_by_session_and_by_visitor_window(pool: PgPool) {
    fixture(&pool).await;
    let funnel = |window: Option<u32>| -> Funnel {
        serde_json::from_value(json!({
            "site": SITE, "from": "2026-12-01T00:00:00Z", "to": "2026-12-03T00:00:00Z", "window": window,
            "steps": [{"kind": "page", "value": "/home"}, {"kind": "page", "op": "contains", "value": "pri"}, {"kind": "event", "value": "signup"}]
        }))
        .unwrap()
    };
    let r = serde_json::to_value(query::funnel(&pool, &funnel(None)).await.unwrap()).unwrap();
    assert_eq!(
        r,
        json!({"steps": [
            {"label": "Page is /home", "sessions": 2, "conversion": 1.0, "dropoff": 0},
            {"label": "Page contains pri", "sessions": 2, "conversion": 1.0, "dropoff": 0},
            {"label": "Event is signup", "sessions": 1, "conversion": 0.5, "dropoff": 1}
        ]})
    );
    let counts = |r: query::FunnelResult| r.steps.iter().map(|s| s.sessions).collect::<Vec<_>>();
    assert_eq!(
        counts(query::funnel(&pool, &funnel(Some(3600))).await.unwrap()),
        [2, 2, 1]
    );
    // 60 s from the first step: A's /pricing is exactly 60 s later, the signup and B's /pricing are not.
    assert_eq!(
        counts(query::funnel(&pool, &funnel(Some(60))).await.unwrap()),
        [2, 1, 0]
    );
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn realtime_last_30_minutes(pool: PgPool) {
    fixture(&pool).await;
    ev(
        &pool,
        10,
        "2026-12-02T12:04:10Z",
        "pageview",
        "/live",
        Some((A, 0xa3)),
        None,
        None,
        Some(&DE),
    )
    .await;
    let live = query::realtime_at(&pool, SITE, t("2026-12-02T12:05:30Z"))
        .await
        .unwrap();
    let r: Value = serde_json::from_str(live.get()).unwrap();
    assert_eq!(
        (
            r["visitors_5m"].clone(),
            r["visitors_30m"].clone(),
            r["pageviews_30m"].clone()
        ),
        (json!(1), json!(1), json!(2))
    );
    let minutes = r["minutes"].as_array().unwrap();
    assert_eq!(minutes.len(), 30);
    assert_eq!(
        minutes[0],
        json!({"t": "2026-12-02T11:36:00Z", "pageviews": 0})
    );
    assert_eq!(
        minutes[24],
        json!({"t": "2026-12-02T12:00:00Z", "pageviews": 1})
    );
    assert_eq!(
        minutes[29],
        json!({"t": "2026-12-02T12:05:00Z", "pageviews": 0})
    );
    assert_eq!(r["pages"], json!([{"key": "/live", "count": 1}]));
    assert_eq!(r["countries"], json!([{"key": "DE", "count": 1}]));
    assert_eq!(r["referrers"], json!([]));
    assert_eq!(
        r["recent"],
        json!([
            {"id": 10, "ts": "2026-12-02T12:04:10Z", "name": "pageview", "path": "/live", "referrer": null, "country": "DE", "city": "Berlin"},
            {"id": 9, "ts": "2026-12-02T12:00:00Z", "name": "pageview", "path": "/home", "referrer": null, "country": null, "city": null}
        ])
    );
    let quiet = query::realtime_at(&pool, "b.test", t("2026-12-02T12:05:30Z"))
        .await
        .unwrap();
    let r: Value = serde_json::from_str(quiet.get()).unwrap();
    assert_eq!(
        (
            r["visitors_30m"].clone(),
            r["recent"].clone(),
            r["minutes"].as_array().unwrap().len()
        ),
        (json!(0), json!([]), 30)
    );
}

#[sqlx::test(migrator = "xtrackr_core::db::MIGRATOR")]
async fn event_pages_are_keyset_newest_first(pool: PgPool) {
    fixture(&pool).await;
    let (from, to) = (t("2026-12-01T00:00:00Z"), t("2026-12-03T00:00:00Z"));
    let page = |before, filters: Vec<Filter>| {
        let pool = pool.clone();
        async move {
            serde_json::to_value(
                query::events(&pool, SITE, from, to, before, 4, &filters)
                    .await
                    .unwrap(),
            )
            .unwrap()
        }
    };
    let ids = |p: &Value| {
        p["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[0].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let p1 = page(None, vec![]).await;
    assert_eq!(
        (ids(&p1), p1["next"].clone()),
        (vec![9, 8, 7, 6], json!("6"))
    );
    let p2 = page(Some(6), vec![]).await;
    assert_eq!(
        (ids(&p2), p2["next"].clone()),
        (vec![5, 4, 3, 2], json!("2"))
    );
    let p3 = page(Some(2), vec![]).await;
    assert_eq!((ids(&p3), p3["next"].clone()), (vec![1], Value::Null));
    assert_eq!(
        p1["columns"][10],
        json!({"name": "region", "type": "string"})
    );
    assert_eq!(p1["columns"].as_array().unwrap().len(), 17);
    assert_eq!(
        p3["rows"][0],
        json!([
            1,
            "2026-12-01T10:00:00Z",
            "pageview",
            "/home",
            "google.com",
            Uuid::from_u128(A),
            Uuid::from_u128(0xa1),
            null,
            "203.0.113.7",
            "DE",
            "R",
            "Berlin",
            "Windows",
            "Desktop",
            "Chrome",
            1280,
            "en"
        ])
    );
    let us = page(None, vec![Filter::parse("country:eq:US").unwrap()]).await;
    assert_eq!((ids(&us), us["next"].clone()), (vec![8, 7, 6], Value::Null));
    let two = page(
        None,
        vec![
            Filter::parse("page:in:/home,/checkout").unwrap(),
            Filter::parse("device:neq:Mobile").unwrap(),
        ],
    )
    .await;
    assert_eq!(ids(&two), vec![9, 5, 4, 1]);
}
