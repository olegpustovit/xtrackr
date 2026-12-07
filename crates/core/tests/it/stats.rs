use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;
use uuid::Uuid;
use xtrackr_core::components::stats::{self, Day, Row, Totals};

fn at(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn day(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

fn row(key: &str, count: i64) -> Row {
    Row {
        key: key.into(),
        count,
    }
}

struct Ev<'a> {
    site: &'a str,
    ts: &'a str,
    name: &'a str,
    path: &'a str,
    browser: Option<Uuid>,
    session: Option<Uuid>,
    referrer: Option<&'a str>,
    utm: Option<&'a str>,
}

fn pv<'a>(ts: &'a str, path: &'a str, browser: Option<Uuid>) -> Ev<'a> {
    Ev {
        site: "a.com",
        ts,
        name: "pageview",
        path,
        browser,
        session: browser,
        referrer: None,
        utm: None,
    }
}

async fn insert(pool: &PgPool, evs: &[Ev<'_>]) {
    for e in evs {
        sqlx::query(
            "INSERT INTO events (client_id, site, browser_id, session_id, ts, name, path, referrer, utm_source, browser_family)
             VALUES (gen_random_uuid(), $1, $2, $3, $4, $5, $6, $7, $8, 0)",
        )
        .bind(e.site)
        .bind(e.browser)
        .bind(e.session)
        .bind(at(e.ts))
        .bind(e.name)
        .bind(e.path)
        .bind(e.referrer)
        .bind(e.utm)
        .execute(pool)
        .await
        .unwrap();
    }
}

async fn order(pool: &PgPool, site: &str, id: &str, value: Option<i64>, first_seen: &str) {
    sqlx::query(
        "INSERT INTO orders (site, order_id, sources, reports, value_cents, first_seen, updated_at)
         VALUES ($1, $2, '{webhook}', 1, $3, $4, $4)",
    )
    .bind(site)
    .bind(id)
    .bind(value)
    .bind(at(first_seen))
    .execute(pool)
    .await
    .unwrap();
}

/// Range 2026-12-01..2026-12-04: activity on the 1st and 3rd, the 2nd empty, plus rows just outside.
async fn fixture(pool: &PgPool) {
    super::event::workspace(pool, &["a.com", "b.com", "none.com"]).await;
    let b1 = Some(Uuid::from_u128(1));
    let b2 = Some(Uuid::from_u128(2));
    insert(
        pool,
        &[
            pv("2026-11-27T23:59:59.999Z", "/out", b2),
            pv("2026-11-28T00:00:00Z", "/out", b1),
            pv("2026-11-30T23:59:59.999Z", "/out", b1),
            Ev {
                referrer: Some("r.com"),
                utm: Some("news"),
                ..pv("2026-12-01T00:00:00Z", "/a", b1)
            },
            pv("2026-12-01T10:00:00Z", "/a", b1),
            // Cookieless: no browser, no session.
            Ev {
                referrer: Some("r.com"),
                ..pv("2026-12-01T11:00:00Z", "/b", None)
            },
            Ev {
                name: "signup",
                ..pv("2026-12-01T12:00:00Z", "/b", b1)
            },
            Ev {
                utm: Some("ads"),
                ..pv("2026-12-03T23:59:59.999Z", "/b", b2)
            },
            pv("2026-12-04T00:00:00Z", "/out", b2),
            Ev {
                site: "b.com",
                ..pv("2026-12-01T10:00:00Z", "/other", b2)
            },
        ],
    )
    .await;
    order(pool, "a.com", "o-before", Some(9), "2026-11-30T23:59:59Z").await;
    order(pool, "a.com", "o1", Some(1000), "2026-12-01T00:00:00Z").await;
    order(pool, "a.com", "o2", Some(500), "2026-12-03T08:00:00Z").await;
    order(pool, "a.com", "o3", None, "2026-12-03T09:00:00Z").await;
    order(pool, "a.com", "o-after", Some(9), "2026-12-04T00:00:00Z").await;
    order(pool, "b.com", "o1", Some(7), "2026-12-01T00:00:00Z").await;
}

fn d(s: &str, pageviews: i64, visitors: i64, sessions: i64, conversions: i64) -> Day {
    Day {
        day: day(s),
        pageviews,
        visitors,
        sessions,
        conversions,
    }
}

#[sqlx::test]
async fn report_covers_every_field_and_range_boundaries(pool: PgPool) {
    fixture(&pool).await;
    let r = stats::report(
        &pool,
        "a.com",
        at("2026-12-01T00:00:00Z"),
        at("2026-12-04T00:00:00Z"),
        10,
    )
    .await
    .unwrap();
    assert_eq!(
        r.totals,
        Totals {
            pageviews: 4,
            visitors: 2,
            sessions: 2,
            conversions: 3,
            revenue_cents: 1500
        }
    );
    assert_eq!(
        r.previous,
        Totals {
            pageviews: 2,
            visitors: 1,
            sessions: 1,
            conversions: 1,
            revenue_cents: 9,
        }
    );
    let mut hours = vec![[0; 24]; 7];
    hours[1][0] = 1;
    hours[1][10] = 1;
    hours[1][11] = 1;
    hours[3][23] = 1;
    assert_eq!(r.hours, hours);
    assert_eq!(
        r.days,
        vec![
            d("2026-12-01", 3, 1, 1, 1),
            d("2026-12-02", 0, 0, 0, 0),
            d("2026-12-03", 1, 1, 1, 2)
        ]
    );
    assert_eq!(r.pages, vec![row("/a", 2), row("/b", 2)]);
    assert_eq!(r.referrers, vec![row("r.com", 2)]);
    assert_eq!(r.utm_sources, vec![row("ads", 1), row("news", 1)]);
    assert_eq!(r.events, vec![row("signup", 1)]);
}

#[sqlx::test]
async fn report_limits_top_lists(pool: PgPool) {
    fixture(&pool).await;
    let r = stats::report(
        &pool,
        "a.com",
        at("2026-12-01T00:00:00Z"),
        at("2026-12-04T00:00:00Z"),
        1,
    )
    .await
    .unwrap();
    assert_eq!(r.hours.iter().flatten().sum::<i64>(), 4);
    assert_eq!(r.pages, vec![row("/a", 2)]);
    assert_eq!(r.utm_sources, vec![row("ads", 1)]);
    assert_eq!(r.events, vec![row("signup", 1)]);
}

#[sqlx::test]
async fn report_without_data_has_empty_days(pool: PgPool) {
    fixture(&pool).await;
    let r = stats::report(
        &pool,
        "none.com",
        at("2026-12-01T00:00:00Z"),
        at("2026-12-03T00:00:00Z"),
        10,
    )
    .await
    .unwrap();
    assert_eq!(
        r.totals,
        Totals {
            pageviews: 0,
            visitors: 0,
            sessions: 0,
            conversions: 0,
            revenue_cents: 0
        }
    );
    assert_eq!(
        r.days,
        vec![d("2026-12-01", 0, 0, 0, 0), d("2026-12-02", 0, 0, 0, 0)]
    );
    assert!(
        r.pages.is_empty()
            && r.referrers.is_empty()
            && r.utm_sources.is_empty()
            && r.events.is_empty()
    );
}

#[sqlx::test]
async fn report_empty_range(pool: PgPool) {
    fixture(&pool).await;
    let t = at("2026-12-01T00:00:00Z");
    let r = stats::report(&pool, "a.com", t, t, 10).await.unwrap();
    assert!(r.days.is_empty());
    assert_eq!(r.previous, Totals::default());
    assert_eq!(r.hours, vec![[0; 24]; 7]);
    assert_eq!(r.totals.pageviews, 0);
}

#[sqlx::test]
async fn sites_lists_distinct_sites(pool: PgPool) {
    assert!(stats::sites(&pool).await.unwrap().is_empty());
    fixture(&pool).await;
    assert_eq!(
        stats::sites(&pool).await.unwrap(),
        vec!["a.com".to_string(), "b.com".to_string()]
    );
}
