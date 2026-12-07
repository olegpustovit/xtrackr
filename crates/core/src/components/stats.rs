//! Read-side reports for the owner dashboard.
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sqlx::PgPool;

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Totals {
    pub pageviews: i64,
    /// Distinct browser IDs (consented visitors only; cookieless hits have none).
    pub visitors: i64,
    pub sessions: i64,
    /// Canonical orders.
    pub conversions: i64,
    pub revenue_cents: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Day {
    pub day: NaiveDate,
    pub pageviews: i64,
    pub visitors: i64,
    pub sessions: i64,
    pub conversions: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Row {
    pub key: String,
    pub count: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Report {
    pub totals: Totals,
    pub previous: Totals,
    pub days: Vec<Day>,
    /// Pageviews by UTC hour, Monday first.
    pub hours: Vec<[i64; 24]>,
    pub pages: Vec<Row>,
    pub referrers: Vec<Row>,
    pub utm_sources: Vec<Row>,
    /// Non-pageview event names (custom events and goals) by count.
    pub events: Vec<Row>,
}

/// Report for one site in [from, to). Top lists are limited to `limit` rows. Days are UTC.
pub async fn report(
    pool: &PgPool,
    site: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    limit: i64,
) -> Result<Report, sqlx::Error> {
    // Two scans of events_site_ts, run concurrently: days and totals, plus top lists and hours.
    let (day_rows, top_rows) = tokio::try_join!(
        // ROLLUP adds the totals row (day NULL); generate_series keeps empty days.
        sqlx::query!(
            r#"
            WITH e AS (
                SELECT prior, day,
                       count(*) FILTER (WHERE name = 'pageview') AS pageviews,
                       count(DISTINCT browser_id) AS visitors,
                       count(DISTINCT session_id) AS sessions
                FROM (SELECT ts < $2 AS prior,
                             CASE WHEN ts >= $2 THEN (ts AT TIME ZONE 'UTC')::date END AS day,
                             name, browser_id, session_id
                      FROM events WHERE site = $1 AND ts >= ($2::timestamptz AT TIME ZONE 'UTC' - ($3::timestamptz - $2::timestamptz))
                             AT TIME ZONE 'UTC' AND ts < $3) x
                GROUP BY prior, ROLLUP (day)
                HAVING NOT prior OR GROUPING(day) = 1
            ), o AS (
                SELECT prior, day, count(*) AS conversions, sum(value_cents)::int8 AS revenue
                FROM (SELECT first_seen < $2 AS prior,
                             CASE WHEN first_seen >= $2 THEN (first_seen AT TIME ZONE 'UTC')::date END AS day,
                             value_cents
                      FROM orders WHERE site = $1 AND first_seen >= ($2::timestamptz AT TIME ZONE 'UTC' - ($3::timestamptz - $2::timestamptz))
                             AT TIME ZONE 'UTC' AND first_seen < $3) x
                GROUP BY prior, ROLLUP (day)
                HAVING NOT prior OR GROUPING(day) = 1
            ), d AS (
                SELECT false AS prior, g::date AS day
                FROM generate_series(date_trunc('day', $2 AT TIME ZONE 'UTC'),
                                     ($3 AT TIME ZONE 'UTC') - interval '1 microsecond',
                                     interval '1 day') g
                UNION ALL VALUES (false, NULL::date), (true, NULL::date)
            )
            SELECT d.prior AS "prior!", d.day AS "day?",
                   coalesce(e.pageviews, 0) AS "pageviews!",
                   coalesce(e.visitors, 0) AS "visitors!",
                   coalesce(e.sessions, 0) AS "sessions!",
                   coalesce(o.conversions, 0) AS "conversions!",
                   coalesce(o.revenue, 0) AS "revenue_cents!"
            FROM d
            LEFT JOIN e ON e.prior = d.prior AND coalesce(e.day, 'infinity') = coalesce(d.day, 'infinity')
            LEFT JOIN o ON o.prior = d.prior AND coalesce(o.day, 'infinity') = coalesce(d.day, 'infinity')
            ORDER BY d.day NULLS FIRST
            "#,
            site,
            from,
            to
        )
        .fetch_all(pool),
        // One pass with GROUPING SETS; kind 0 pages, 1 referrers, 2 utm sources, 3 events, 4 hours.
        sqlx::query!(
            r#"
            SELECT kind AS "kind!", key AS "key?", bucket AS "bucket?", n AS "count!"
            FROM (
                SELECT kind, key, bucket, n, row_number() OVER (PARTITION BY kind ORDER BY n DESC, key) AS rn
                FROM (
                    SELECT CASE WHEN GROUPING(path) = 0 THEN 0
                                WHEN GROUPING(referrer) = 0 THEN 1
                                WHEN GROUPING(utm_source) = 0 THEN 2
                                WHEN GROUPING(ev) = 0 THEN 3
                                ELSE 4 END AS kind,
                           coalesce(path, referrer, utm_source, ev) AS key, bucket,
                           count(*) AS n
                    FROM (SELECT CASE WHEN name = 'pageview' THEN path END AS path,
                                 CASE WHEN name = 'pageview' THEN referrer END AS referrer,
                                 CASE WHEN name = 'pageview' THEN utm_source END AS utm_source,
                                 CASE WHEN name <> 'pageview' THEN name END AS ev,
                                 CASE WHEN name = 'pageview' THEN
                                     (extract(isodow FROM ts AT TIME ZONE 'UTC')::int - 1) * 24
                                     + extract(hour FROM ts AT TIME ZONE 'UTC')::int
                                 END AS bucket
                          FROM events WHERE site = $1 AND ts >= $2 AND ts < $3) x
                    GROUP BY GROUPING SETS ((path), (referrer), (utm_source), (ev), (bucket))
                ) g
                WHERE key IS NOT NULL OR bucket IS NOT NULL
            ) r
            WHERE kind = 4 OR rn <= $4
            ORDER BY kind, rn
            "#,
            site,
            from,
            to,
            limit
        )
        .fetch_all(pool),
    )?;

    let mut totals = Totals::default();
    let mut previous = Totals::default();
    let mut days = Vec::with_capacity(day_rows.len().saturating_sub(2));
    for r in day_rows {
        match r.day {
            Some(day) => days.push(Day {
                day,
                pageviews: r.pageviews,
                visitors: r.visitors,
                sessions: r.sessions,
                conversions: r.conversions,
            }),
            None => {
                let period = if r.prior { &mut previous } else { &mut totals };
                *period = Totals {
                    pageviews: r.pageviews,
                    visitors: r.visitors,
                    sessions: r.sessions,
                    conversions: r.conversions,
                    revenue_cents: r.revenue_cents,
                }
            }
        }
    }

    let mut lists: [Vec<Row>; 4] = Default::default();
    let mut hours = vec![[0; 24]; 7];
    for r in top_rows {
        if let Some(bucket) = r.bucket {
            let bucket = bucket as usize;
            hours[bucket / 24][bucket % 24] = r.count;
        }
        if let Some(key) = r.key
            && let Some(list) = lists.get_mut(r.kind as usize)
        {
            list.push(Row {
                key,
                count: r.count,
            });
        }
    }
    let [pages, referrers, utm_sources, events] = lists;
    Ok(Report {
        totals,
        previous,
        days,
        hours,
        pages,
        referrers,
        utm_sources,
        events,
    })
}

/// Sites that have events, for the dashboard picker.
pub async fn sites(pool: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    // Loose index scan over events_site_ts: one index probe per distinct site.
    sqlx::query_scalar!(
        r#"
        WITH RECURSIVE s AS (
            (SELECT site FROM events ORDER BY site LIMIT 1)
            UNION ALL
            SELECT (SELECT e.site FROM events e WHERE e.site > s.site ORDER BY e.site LIMIT 1)
            FROM s WHERE s.site IS NOT NULL
        )
        SELECT site AS "site!" FROM s WHERE site IS NOT NULL
        "#
    )
    .fetch_all(pool)
    .await
}
