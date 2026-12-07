//! Read side of insights (docs/insights.md): the query engine, CSV export, realtime, funnels,
//! the raw event grid and the catalog for the UI.
//!
//! Dynamic SQL is assembled with \`QueryBuilder\` from \`&'static str\` fragments picked by the enums
//! below (columns, aliases, operators); every request value goes in through \`push_bind\`.
//! Every statement runs in its own transaction with \`SET LOCAL statement_timeout\`.

use std::time::Instant;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::{PgPool, Postgres, QueryBuilder};

/// Longest range a query, funnel or event page may cover.
pub const MAX_DAYS: i64 = 400;
/// Rows per query page.
pub const MAX_ROWS: u32 = 10_000;
/// Rows in a CSV export.
pub const MAX_CSV_ROWS: u32 = 100_000;
/// Rows per raw event page.
pub const MAX_EVENTS_PAGE: u32 = 5_000;
const DEFAULT_ROWS: u32 = 100;
const MAX_FILTERS: usize = 20;
const MAX_IN_VALUES: usize = 200;
const RECENT: i64 = 50;

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// The request is not a valid query; the message is shown to the user.
    #[error("{0}")]
    Invalid(&'static str),
    #[error("insights query failed")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for QueryError {
    fn from(e: sqlx::Error) -> Self {
        // 57014 query_canceled: our statement_timeout fired.
        let timeout = e
            .as_database_error()
            .and_then(|d| d.code())
            .is_some_and(|c| c == "57014");
        if timeout {
            Self::Invalid(
                "the query took longer than 5 s: narrow the range or use fewer dimensions",
            )
        } else {
            Self::Database(e)
        }
    }
}

// Labels as in ua.rs (a unit test keeps them in step).
macro_rules! os_sql {
    () => {
        "CASE c.os WHEN 0 THEN 'Other' WHEN 1 THEN 'Windows' WHEN 2 THEN 'macOS' WHEN 3 THEN 'iOS' WHEN 4 THEN 'Android' WHEN 5 THEN 'Linux' WHEN 6 THEN 'ChromeOS' END"
    };
}
macro_rules! device_sql {
    () => {
        "CASE c.device WHEN 0 THEN 'Desktop' WHEN 1 THEN 'Mobile' WHEN 2 THEN 'Tablet' WHEN 3 THEN 'Bot' END"
    };
}
macro_rules! browser_sql {
    () => {
        "CASE c.browser WHEN 0 THEN 'Other' WHEN 1 THEN 'Chrome' WHEN 2 THEN 'Safari' WHEN 3 THEN 'Firefox' WHEN 4 THEN 'Edge' WHEN 5 THEN 'Opera' WHEN 6 THEN 'Samsung Internet' WHEN 7 THEN 'In-app' END"
    };
}
/// RFC 3339 UTC with whole seconds, e.g. 2026-12-01T00:00:00Z.
macro_rules! iso_sql {
    ($ts:literal) => {
        concat!(
            "to_char(",
            $ts,
            " AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')"
        )
    };
}

/// A closed list of names with labels, value types and SQL fragments.
macro_rules! catalog {
    ($(#[$m:meta])* $ty:ident { $($v:ident $name:literal $label:literal $kind:literal => $sql:expr,)+ }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $ty { $($v),+ }

        impl $ty {
            pub const ALL: &[Self] = &[$(Self::$v),+];
            pub const fn name(self) -> &'static str { match self { $(Self::$v => $name),+ } }
            pub const fn label(self) -> &'static str { match self { $(Self::$v => $label),+ } }
            pub const fn kind(self) -> &'static str { match self { $(Self::$v => $kind),+ } }
            #[allow(dead_code, reason = "Op has no fragment of its own")]
            const fn sql(self) -> &'static str { match self { $(Self::$v => $sql),+ } }
        }
    };
}

catalog!(
    /// Aggregates over the base rows (browser_id, name, value_cents, and sn/spv/secs per session).
    Metric {
        Visitors "visitors" "Visitors" "int" => "count(DISTINCT browser_id)",
        Pageviews "pageviews" "Pageviews" "int" => "count(*) FILTER (WHERE name = 'pageview')",
        Sessions "sessions" "Sessions" "int" => "count(*) FILTER (WHERE sn = 1)",
        Events "events" "Events" "int" => "count(*)",
        BounceRate "bounce_rate" "Bounce rate" "float" => "coalesce(round((count(*) FILTER (WHERE sn = 1 AND spv <= 1))::numeric / nullif(count(*) FILTER (WHERE sn = 1), 0), 4), 0)",
        AvgSessionSeconds "avg_session_seconds" "Avg. session" "float" => "coalesce(round(avg(secs) FILTER (WHERE sn = 1), 1), 0)",
        PagesPerSession "pages_per_session" "Pages / session" "float" => "coalesce(round(avg(spv) FILTER (WHERE sn = 1), 2), 0)",
        Conversions "conversions" "Conversions" "int" => "count(*) FILTER (WHERE name = 'order')",
        RevenueCents "revenue_cents" "Revenue" "int" => "coalesce(sum(value_cents) FILTER (WHERE name = 'order'), 0)::int8",
    }
);

catalog!(
    /// Expressions over \`events e\`, \`event_context c\` and the per-session window \`s\`.
    Dimension {
        Page "page" "Page" "string" => "e.path",
        EntryPage "entry_page" "Entry page" "string" => "first_value(e.path) OVER s",
        ExitPage "exit_page" "Exit page" "string" => "last_value(e.path) OVER s",
        Referrer "referrer" "Referrer" "string" => "e.referrer",
        UtmSource "utm_source" "UTM source" "string" => "e.utm_source",
        UtmMedium "utm_medium" "UTM medium" "string" => "e.utm_medium",
        UtmCampaign "utm_campaign" "UTM campaign" "string" => "e.utm_campaign",
        UtmTerm "utm_term" "UTM term" "string" => "c.utm_term",
        UtmContent "utm_content" "UTM content" "string" => "c.utm_content",
        Country "country" "Country" "string" => "c.country",
        Region "region" "Region" "string" => "c.region",
        City "city" "City" "string" => "c.city",
        Os "os" "OS" "string" => os_sql!(),
        Device "device" "Device" "string" => device_sql!(),
        Browser "browser" "Browser" "string" => browser_sql!(),
        BrowserVersion "browser_version" "Browser version" "string" => concat!("CASE WHEN c.browser_ver IS NOT NULL THEN (", browser_sql!(), ") || ' ' || c.browser_ver END"),
        Screen "screen" "Screen" "string" => "CASE WHEN c.screen_w < 576 THEN '<576' WHEN c.screen_w < 768 THEN '576-767' WHEN c.screen_w < 992 THEN '768-991' WHEN c.screen_w < 1200 THEN '992-1199' WHEN c.screen_w IS NOT NULL THEN '1200+' END",
        Language "language" "Language" "string" => "c.language",
        Event "event" "Event" "string" => "e.name",
        Hour "hour" "Hour" "int" => "extract(hour FROM e.ts AT TIME ZONE 'UTC')::int",
        Weekday "weekday" "Weekday" "int" => "extract(isodow FROM e.ts AT TIME ZONE 'UTC')::int",
        Ip "ip" "IP address" "string" => "host(c.ip)",
    }
);

catalog!(
    Op {
        Eq "eq" "is" "" => "",
        Neq "neq" "is not" "" => "",
        Contains "contains" "contains" "" => "",
        NotContains "not_contains" "does not contain" "" => "",
        In "in" "is any of" "" => "",
        Gt "gt" "greater than" "" => "",
        Lt "lt" "less than" "" => "",
    }
);

catalog!(
    /// Adds a leading "time" dimension: the UTC start of the bucket.
    Granularity {
        Hour "hour" "Hour" "time" => iso_sql!("date_trunc('hour', e.ts, 'UTC')"),
        Day "day" "Day" "time" => iso_sql!("date_trunc('day', e.ts, 'UTC')"),
        Week "week" "Week" "time" => iso_sql!("date_trunc('week', e.ts, 'UTC')"),
        Month "month" "Month" "time" => iso_sql!("date_trunc('month', e.ts, 'UTC')"),
    }
);

impl Dimension {
    /// Reads event_context.
    const fn context(self) -> bool {
        use Dimension::*;
        matches!(
            self,
            UtmTerm
                | UtmContent
                | Country
                | Region
                | City
                | Os
                | Device
                | Browser
                | BrowserVersion
                | Screen
                | Language
                | Ip
        )
    }

    /// Needs the per-session window.
    const fn session(self) -> bool {
        matches!(self, Self::EntryPage | Self::ExitPage)
    }

    const fn numeric(self) -> bool {
        matches!(self, Self::Hour | Self::Weekday)
    }
}

impl Metric {
    const fn session(self) -> bool {
        matches!(
            self,
            Self::Sessions | Self::BounceRate | Self::AvgSessionSeconds | Self::PagesPerSession
        )
    }
}

/// A filter value as sent: a string or number, or a list for \`in\`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Text(String),
    Number(serde_json::Number),
    List(Vec<Scalar>),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Scalar {
    Text(String),
    Number(serde_json::Number),
}

impl Scalar {
    fn into_string(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Number(n) => n.to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Filter {
    pub dim: Dimension,
    pub op: Op,
    pub value: Value,
}

impl Filter {
    /// The dashboard URL form \`dim:op:value\` (\`in\` takes comma-separated values).
    pub fn parse(s: &str) -> Result<Self, QueryError> {
        let mut parts = s.splitn(3, ':');
        let (Some(dim), Some(op), Some(value)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(QueryError::Invalid("a filter is dim:op:value"));
        };
        let dim = *Dimension::ALL
            .iter()
            .find(|d| d.name() == dim)
            .ok_or(QueryError::Invalid("unknown filter dimension"))?;
        let op = *Op::ALL
            .iter()
            .find(|o| o.name() == op)
            .ok_or(QueryError::Invalid("unknown filter operator"))?;
        let value = Value::Text(value.to_owned());
        Ok(Self { dim, op, value })
    }

    fn bound(&self) -> Result<Bound, QueryError> {
        let scalar = || match &self.value {
            Value::Text(s) => Ok(s.clone()),
            Value::Number(n) => Ok(n.to_string()),
            Value::List(_) => Err(QueryError::Invalid("only the in operator takes a list")),
        };
        Ok(match self.op {
            Op::In => {
                let list: Vec<String> = match &self.value {
                    Value::List(l) => l.iter().cloned().map(Scalar::into_string).collect(),
                    Value::Text(s) => s.split(',').map(|v| v.trim().to_owned()).collect(),
                    Value::Number(n) => vec![n.to_string()],
                };
                if list.len() > MAX_IN_VALUES {
                    return Err(QueryError::Invalid("in takes at most 200 values"));
                }
                Bound::List(list)
            }
            Op::Gt | Op::Lt => {
                if !self.dim.numeric() {
                    return Err(QueryError::Invalid(
                        "gt and lt need a numeric dimension (hour, weekday)",
                    ));
                }
                let n = scalar()?
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or(QueryError::Invalid("gt and lt need a number"))?;
                Bound::Number(n)
            }
            _ => Bound::Text(scalar()?),
        })
    }
}

/// A validated filter value, ready to bind.
#[derive(Debug)]
enum Bound {
    Text(String),
    List(Vec<String>),
    Number(f64),
}

/// \`expr\` compared with the filter value. Missing values compare as "" (as in the UI).
fn push_filter(qb: &mut QueryBuilder<Postgres>, expr: &'static str, op: Op, value: Bound) {
    qb.push(" AND ");
    let text = |qb: &mut QueryBuilder<Postgres>| {
        qb.push("coalesce((").push(expr).push(")::text, '')");
    };
    match (op, value) {
        (Op::Gt | Op::Lt, Bound::Number(n)) => {
            qb.push("(")
                .push(expr)
                .push(if op == Op::Gt { ") > " } else { ") < " });
            qb.push_bind(n);
        }
        (Op::In, Bound::List(list)) => {
            text(qb);
            qb.push(" = ANY(").push_bind(list).push(")");
        }
        (Op::Contains | Op::NotContains, Bound::Text(v)) => {
            qb.push("strpos(lower(");
            text(qb);
            qb.push("), lower(").push_bind(v);
            qb.push(if op == Op::Contains {
                ")) > 0"
            } else {
                ")) = 0"
            });
        }
        (op, Bound::Text(v)) => {
            text(qb);
            qb.push(if op == Op::Neq { " <> " } else { " = " })
                .push_bind(v);
        }
        // bound() pairs ops and values; anything else matches nothing.
        _ => {
            qb.push("false");
        }
    }
}

fn check_range(from: DateTime<Utc>, to: DateTime<Utc>) -> Result<(), QueryError> {
    if to <= from {
        return Err(QueryError::Invalid("from must be before to"));
    }
    if to - from > TimeDelta::days(MAX_DAYS) {
        return Err(QueryError::Invalid("the range is limited to 400 days"));
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sort {
    pub by: String,
    #[serde(default)]
    pub desc: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Query {
    pub site: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub metrics: Vec<Metric>,
    #[serde(default)]
    pub dimensions: Vec<Dimension>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub granularity: Option<Granularity>,
    #[serde(default)]
    pub sort: Option<Sort>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: u32,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Column {
    pub name: &'static str,
    pub kind: &'static str,
    #[serde(rename = "type")]
    pub value_type: &'static str,
}

/// Columnar result: one JSON array per row, dimensions first, then metrics.
#[derive(Debug, Serialize)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Box<RawValue>>,
    pub total_rows: i64,
    /// null for dimensions, the metric over all filtered rows otherwise.
    pub totals: Box<RawValue>,
    pub elapsed_ms: u64,
}

const DIM: [&str; 4] = ["d0", "d1", "d2", "d3"];
const MET: [&str; 9] = ["m0", "m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8"];
const FIL: [&str; MAX_FILTERS] = [
    "f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14",
    "f15", "f16", "f17", "f18", "f19",
];

/// Validate and build the one statement of a query; rows are (row json, count, rank, groups).
/// Shape: b = events in range (+ context, + session window), g = grouped with a grand-total
/// grouping set, then ranked by the sort and cut to the page; the totals row has rank 0.
fn build(q: &Query, max_rows: u32) -> Result<(QueryBuilder<Postgres>, Vec<Column>), QueryError> {
    check_range(q.from, q.to)?;
    if q.metrics.is_empty() {
        return Err(QueryError::Invalid("pick at least one metric"));
    }
    if q.dimensions.len() > 3 {
        return Err(QueryError::Invalid("at most 3 dimensions"));
    }
    if q.filters.len() > MAX_FILTERS {
        return Err(QueryError::Invalid("at most 20 filters"));
    }
    let dupes = |n: usize, at: &dyn Fn(usize) -> &'static str| {
        (0..n).any(|i| (0..i).any(|j| at(i) == at(j)))
    };
    if dupes(q.metrics.len(), &|i| q.metrics[i].name())
        || dupes(q.dimensions.len(), &|i| q.dimensions[i].name())
    {
        return Err(QueryError::Invalid("a metric or dimension is listed twice"));
    }
    let limit = q.limit.unwrap_or(DEFAULT_ROWS.min(max_rows));
    if limit > max_rows {
        return Err(QueryError::Invalid(if max_rows == MAX_CSV_ROWS {
            "limit is at most 100000"
        } else {
            "limit is at most 10000"
        }));
    }
    let filters = q
        .filters
        .iter()
        .map(|f| Ok((f.dim, f.op, f.bound()?)))
        .collect::<Result<Vec<_>, QueryError>>()?;

    // (name, type, sql) of each dimension column, "time" first.
    let dims: Vec<(&'static str, &'static str, &'static str)> = q
        .granularity
        .map(|g| ("time", "time", g.sql()))
        .into_iter()
        .chain(q.dimensions.iter().map(|d| (d.name(), d.kind(), d.sql())))
        .collect();
    let columns: Vec<Column> = dims
        .iter()
        .map(|&(name, value_type, _)| Column {
            name,
            kind: "dimension",
            value_type,
        })
        .chain(q.metrics.iter().map(|m| Column {
            name: m.name(),
            kind: "metric",
            value_type: m.kind(),
        }))
        .collect();
    let alias = |name: &str| -> Option<&'static str> {
        let i = columns.iter().position(|c| c.name == name)?;
        Some(if i < dims.len() {
            DIM[i]
        } else {
            MET[i - dims.len()]
        })
    };
    let (sort, desc) = match &q.sort {
        Some(s) => (
            alias(&s.by).ok_or(QueryError::Invalid(
                "sort.by must be one of the query's columns",
            ))?,
            s.desc,
        ),
        None if q.granularity.is_some() => (DIM[0], false),
        None => (MET[0], true),
    };
    let session = q.metrics.iter().any(|m| m.session())
        || q.dimensions
            .iter()
            .chain(q.filters.iter().map(|f| &f.dim))
            .any(|d| d.session());
    let context = q
        .dimensions
        .iter()
        .chain(q.filters.iter().map(|f| &f.dim))
        .any(|d| d.context());

    let mut qb = QueryBuilder::new("WITH b AS (SELECT e.browser_id, e.name, e.value_cents");
    for (i, (_, _, sql)) in dims.iter().enumerate() {
        qb.push(", ").push(sql).push(" AS ").push(DIM[i]);
    }
    for (i, f) in q.filters.iter().enumerate() {
        qb.push(", ").push(f.dim.sql()).push(" AS ").push(FIL[i]);
    }
    if session {
        qb.push(
            ", CASE WHEN e.session_id IS NOT NULL THEN row_number() OVER s END AS sn, \
             count(*) FILTER (WHERE e.name = 'pageview') OVER s AS spv, \
             extract(epoch FROM max(e.ts) OVER s - min(e.ts) OVER s) AS secs",
        );
    }
    qb.push(" FROM events e");
    if context {
        // Capture stamps a context with its event's ts, so the range also bounds the context scan.
        qb.push(" LEFT JOIN event_context c ON c.client_id = e.client_id AND c.site = ")
            .push_bind(q.site.clone())
            .push(" AND c.ts >= ")
            .push_bind(q.from)
            .push(" AND c.ts < ")
            .push_bind(q.to);
    }
    qb.push(" WHERE e.site = ")
        .push_bind(q.site.clone())
        .push(" AND e.ts >= ")
        .push_bind(q.from)
        .push(" AND e.ts < ")
        .push_bind(q.to);
    if session {
        // Session metrics and entry/exit pages see the whole session (in range), before filters.
        qb.push(
            " WINDOW s AS (PARTITION BY e.session_id ORDER BY e.ts, e.id \
             ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)",
        );
    }
    qb.push("), g AS (SELECT count(*) AS cnt, ");
    if dims.is_empty() {
        qb.push("false AS grp");
    } else {
        qb.push("GROUPING(");
        push_list(&mut qb, &DIM[..dims.len()]);
        qb.push(") = 0 AS grp");
    }
    for d in &DIM[..dims.len()] {
        qb.push(", ").push(d);
    }
    for (i, m) in q.metrics.iter().enumerate() {
        qb.push(", ").push(m.sql()).push(" AS ").push(MET[i]);
    }
    qb.push(" FROM b WHERE true");
    for (i, (_, op, value)) in filters.into_iter().enumerate() {
        push_filter(&mut qb, FIL[i], op, value);
    }
    if !dims.is_empty() {
        qb.push(" GROUP BY GROUPING SETS ((");
        push_list(&mut qb, &DIM[..dims.len()]);
        qb.push("), ())");
    }
    qb.push(") SELECT r, cnt, rn, n FROM (SELECT json_build_array(");
    push_list(
        &mut qb,
        &DIM[..dims.len()]
            .iter()
            .chain(&MET[..q.metrics.len()])
            .copied()
            .collect::<Vec<_>>(),
    );
    qb.push(")::text AS r, cnt, CASE WHEN grp THEN row_number() OVER (PARTITION BY grp ORDER BY ")
        .push(sort)
        .push(if desc {
            " DESC NULLS LAST"
        } else {
            " ASC NULLS LAST"
        });
    for d in &DIM[..dims.len()] {
        qb.push(", ").push(d).push(" NULLS LAST");
    }
    qb.push(") ELSE 0 END AS rn, count(*) FILTER (WHERE grp) OVER () AS n FROM g) x WHERE rn = 0 OR (rn > ")
        .push_bind(i64::from(q.offset))
        .push(" AND rn <= ")
        .push_bind(i64::from(q.offset) + i64::from(limit))
        .push(") ORDER BY rn");
    Ok((qb, columns))
}

fn push_list(qb: &mut QueryBuilder<Postgres>, items: &[&'static str]) {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push(item);
    }
}

/// Run one statement under the 5 s statement timeout.
async fn rows<T>(pool: &PgPool, mut qb: QueryBuilder<Postgres>) -> Result<Vec<T>, QueryError>
where
    T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let mut tx = pool.begin().await?;
    sqlx::query!("SET LOCAL statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    // Unnamed statement: always a custom plan for these bind values (a cached generic plan measured
    // 1.7x slower on 1M events), and one-off SQL shapes stay out of the statement cache.
    let rows = qb
        .build_query_as::<T>()
        .persistent(false)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rows)
}

fn raw(json: String) -> Result<Box<RawValue>, QueryError> {
    RawValue::from_string(json).map_err(|_| QueryError::Invalid("unexpected result"))
}

async fn table(pool: &PgPool, q: &Query, max_rows: u32) -> Result<Table, QueryError> {
    let started = Instant::now();
    let (qb, columns) = build(q, max_rows)?;
    let no_dims = q.dimensions.is_empty() && q.granularity.is_none();
    let mut rows = Vec::new();
    let (mut totals, mut total_rows) = (None, 0);
    for (r, cnt, rn, n) in self::rows::<(String, i64, i64, i64)>(pool, qb).await? {
        if rn != 0 {
            rows.push(raw(r)?);
            total_rows = n;
        } else {
            // Without dimensions the one result row is also the totals row.
            if no_dims && cnt > 0 && q.offset == 0 {
                rows.push(raw(r.clone())?);
            }
            total_rows = if no_dims { i64::from(cnt > 0) } else { n };
            totals = Some(raw(r)?);
        }
    }
    let totals = match totals {
        Some(t) => t,
        None => raw(format!("[{}]", vec!["null"; columns.len()].join(",")))?,
    };
    Ok(Table {
        columns,
        rows,
        total_rows,
        totals,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// POST /api/insights/query.
pub async fn run(pool: &PgPool, q: &Query) -> Result<Table, QueryError> {
    table(pool, q, MAX_ROWS).await
}

/// POST /api/insights/query.csv: every row (up to 100000) as CSV with a header line.
pub async fn csv(pool: &PgPool, q: &Query) -> Result<String, QueryError> {
    let mut q = q.clone();
    q.limit = Some(q.limit.unwrap_or(MAX_CSV_ROWS));
    let t = table(pool, &q, MAX_CSV_ROWS).await?;
    let mut out = String::new();
    let names: Vec<&str> = t.columns.iter().map(|c| c.name).collect();
    out.push_str(&names.join(","));
    out.push('\n');
    for row in &t.rows {
        let cells: Vec<serde_json::Value> = serde_json::from_str(row.get())
            .map_err(|_| QueryError::Invalid("unexpected result"))?;
        for (i, cell) in cells.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            match cell {
                serde_json::Value::Null => {}
                serde_json::Value::String(s) => push_csv_text(&mut out, s),
                other => out.push_str(&other.to_string()),
            }
        }
        out.push('\n');
    }
    Ok(out)
}

/// Quote when needed; a leading = + - @ gets a ' so spreadsheets do not run collected text as a formula.
fn push_csv_text(out: &mut String, s: &str) {
    let formula = s.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let quote = formula || s.contains([',', '"', '\n', '\r']);
    if quote {
        out.push('"');
    }
    if formula {
        out.push('\'');
    }
    out.push_str(&s.replace('"', "\"\""));
    if quote {
        out.push('"');
    }
}

/// GET /api/insights/realtime at the current time.
pub async fn realtime(pool: &PgPool, site: &str) -> Result<Box<RawValue>, QueryError> {
    realtime_at(pool, site, Utc::now()).await
}

/// The last 30 minutes (the current minute and the 29 before it), built as JSON in one statement.
pub async fn realtime_at(
    pool: &PgPool,
    site: &str,
    now: DateTime<Utc>,
) -> Result<Box<RawValue>, QueryError> {
    let mut tx = pool.begin().await?;
    sqlx::query!("SET LOCAL statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let live = sqlx::query_scalar!(
        r#"
        WITH w AS (
            SELECT date_trunc('minute', $2::timestamptz, 'UTC') AS m
        ), r AS MATERIALIZED (
            SELECT e.id, e.ts, e.name, e.path, e.referrer, e.browser_id, c.country, c.city
            FROM w, events e
            LEFT JOIN event_context c ON c.client_id = e.client_id AND c.site = $1
            WHERE e.site = $1 AND e.ts >= (SELECT m FROM w) - interval '29 minutes'
              AND e.ts < (SELECT m FROM w) + interval '1 minute'
        )
        SELECT json_build_object(
            'visitors_5m', (SELECT count(DISTINCT browser_id) FROM r WHERE ts >= $2::timestamptz - interval '5 minutes'),
            'visitors_30m', (SELECT count(DISTINCT browser_id) FROM r),
            'pageviews_30m', (SELECT count(*) FROM r WHERE name = 'pageview'),
            'minutes', (
                SELECT json_agg(json_build_object(
                           't', to_char(g AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                           'pageviews', coalesce(p.n, 0)) ORDER BY g)
                FROM w, generate_series(w.m - interval '29 minutes', w.m, interval '1 minute') g
                LEFT JOIN (SELECT date_trunc('minute', ts, 'UTC') AS t, count(*) AS n
                           FROM r WHERE name = 'pageview' GROUP BY 1) p ON p.t = g),
            'pages', (
                SELECT coalesce(json_agg(json_build_object('key', k, 'count', n) ORDER BY n DESC, k), '[]')
                FROM (SELECT path AS k, count(DISTINCT browser_id) AS n FROM r WHERE name = 'pageview'
                      GROUP BY 1 HAVING count(DISTINCT browser_id) > 0 ORDER BY 2 DESC, 1 LIMIT 10) t),
            'countries', (
                SELECT coalesce(json_agg(json_build_object('key', k, 'count', n) ORDER BY n DESC, k), '[]')
                FROM (SELECT country AS k, count(DISTINCT browser_id) AS n FROM r WHERE country IS NOT NULL
                      GROUP BY 1 HAVING count(DISTINCT browser_id) > 0 ORDER BY 2 DESC, 1 LIMIT 10) t),
            'referrers', (
                SELECT coalesce(json_agg(json_build_object('key', k, 'count', n) ORDER BY n DESC, k), '[]')
                FROM (SELECT referrer AS k, count(DISTINCT browser_id) AS n FROM r
                      WHERE name = 'pageview' AND referrer IS NOT NULL
                      GROUP BY 1 HAVING count(DISTINCT browser_id) > 0 ORDER BY 2 DESC, 1 LIMIT 10) t),
            'recent', (
                SELECT coalesce(json_agg(json_build_object(
                           'id', id, 'ts', to_char(ts AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                           'name', name, 'path', path, 'referrer', referrer, 'country', country, 'city', city)
                           ORDER BY ts DESC, id DESC), '[]')
                FROM (SELECT * FROM r ORDER BY ts DESC, id DESC LIMIT $3) x)
        )::text AS "live!"
        "#,
        site,
        now,
        RECENT
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    raw(live)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Page,
    Event,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOp {
    #[default]
    Eq,
    Contains,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Step {
    pub kind: StepKind,
    #[serde(default)]
    pub op: StepOp,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Funnel {
    pub site: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub steps: Vec<Step>,
    /// Seconds from a visitor's first step; None = within one session.
    #[serde(default)]
    pub window: Option<u32>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FunnelStep {
    pub label: String,
    /// Sessions (no window) or visitors (with a window) that reached this step in order.
    pub sessions: i64,
    /// Share of step 1, 0..1.
    pub conversion: f64,
    /// Lost since the previous step.
    pub dropoff: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FunnelResult {
    pub steps: Vec<FunnelStep>,
}

const STEP: [&str; 8] = ["s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7"];

fn push_step(qb: &mut QueryBuilder<Postgres>, s: &Step) {
    match (s.kind, s.op) {
        (StepKind::Page, StepOp::Eq) => qb
            .push("(v.name = 'pageview' AND v.path = ")
            .push_bind(s.value.clone())
            .push(")"),
        (StepKind::Page, StepOp::Contains) => qb
            .push("(v.name = 'pageview' AND strpos(v.path, ")
            .push_bind(s.value.clone())
            .push(") > 0)"),
        (StepKind::Event, StepOp::Eq) => qb.push("v.name = ").push_bind(s.value.clone()),
        (StepKind::Event, StepOp::Contains) => qb
            .push("strpos(v.name, ")
            .push_bind(s.value.clone())
            .push(") > 0"),
    };
}

/// Step k keeps, per actor, the earliest event matching it after the actor's step k-1 event.
fn build_funnel(f: &Funnel) -> Result<QueryBuilder<Postgres>, QueryError> {
    check_range(f.from, f.to)?;
    if !(2..=8).contains(&f.steps.len()) {
        return Err(QueryError::Invalid("a funnel needs 2 to 8 steps"));
    }
    if f.steps.iter().any(|s| s.value.trim().is_empty()) {
        return Err(QueryError::Invalid("every funnel step needs a value"));
    }
    if f.window
        .is_some_and(|w| w == 0 || i64::from(w) > MAX_DAYS * 86_400)
    {
        return Err(QueryError::Invalid("the window is 1 s to 400 days"));
    }
    let actor = if f.window.is_some() {
        "v.browser_id"
    } else {
        "v.session_id"
    };
    let mut qb = QueryBuilder::new("WITH v AS MATERIALIZED (SELECT v.id, v.ts, v.name, v.path, ");
    qb.push(actor)
        .push(" AS a FROM events v WHERE v.site = ")
        .push_bind(f.site.clone())
        .push(" AND v.ts >= ")
        .push_bind(f.from)
        .push(" AND v.ts < ")
        .push_bind(f.to)
        .push(" AND ")
        .push(actor)
        .push(" IS NOT NULL AND (");
    for (i, s) in f.steps.iter().enumerate() {
        if i > 0 {
            qb.push(" OR ");
        }
        push_step(&mut qb, s);
    }
    qb.push("))");
    for (k, s) in f.steps.iter().enumerate() {
        qb.push(", ").push(STEP[k]);
        if k == 0 {
            qb.push(" AS (SELECT DISTINCT ON (v.a) v.a, v.ts, v.id, v.ts AS t0 FROM v WHERE ");
        } else {
            qb.push(" AS (SELECT DISTINCT ON (v.a) v.a, v.ts, v.id, p.t0 FROM v JOIN ")
                .push(STEP[k - 1])
                .push(" p ON p.a = v.a WHERE (v.ts, v.id) > (p.ts, p.id) AND ");
            if let Some(w) = f.window {
                qb.push("v.ts <= p.t0 + make_interval(secs => ")
                    .push_bind(f64::from(w))
                    .push(") AND ");
            }
        }
        push_step(&mut qb, s);
        qb.push(" ORDER BY v.a, v.ts, v.id)");
    }
    qb.push(" SELECT ARRAY[");
    for (k, step) in STEP[..f.steps.len()].iter().enumerate() {
        if k > 0 {
            qb.push(", ");
        }
        qb.push("(SELECT count(*) FROM ").push(step).push(")");
    }
    qb.push("]::int8[]");
    Ok(qb)
}

/// POST /api/insights/funnel.
pub async fn funnel(pool: &PgPool, f: &Funnel) -> Result<FunnelResult, QueryError> {
    let qb = build_funnel(f)?;
    let (counts,) = rows::<(Vec<i64>,)>(pool, qb)
        .await?
        .pop()
        .ok_or(QueryError::Invalid("unexpected result"))?;
    let first = counts.first().copied().unwrap_or(0);
    let steps = f
        .steps
        .iter()
        .zip(&counts)
        .enumerate()
        .map(|(k, (s, &n))| FunnelStep {
            label: format!(
                "{} {} {}",
                if s.kind == StepKind::Page {
                    "Page"
                } else {
                    "Event"
                },
                if s.op == StepOp::Contains {
                    "contains"
                } else {
                    "is"
                },
                s.value
            ),
            sessions: n,
            conversion: if first > 0 {
                (n as f64 / first as f64 * 10_000.0).round() / 10_000.0
            } else {
                0.0
            },
            dropoff: if k > 0 { counts[k - 1] - n } else { 0 },
        })
        .collect();
    Ok(FunnelResult { steps })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct EventColumn {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub value_type: &'static str,
}

#[derive(Debug, Serialize)]
pub struct EventPage {
    pub columns: Vec<EventColumn>,
    pub rows: Vec<Box<RawValue>>,
    /// Pass as \`before\` for the next (older) page; null on the last page.
    pub next: Option<String>,
}

const EVENT_COLUMNS: [(&str, &str); 17] = [
    ("id", "int"),
    ("ts", "time"),
    ("name", "string"),
    ("path", "string"),
    ("referrer", "string"),
    ("browser_id", "string"),
    ("session_id", "string"),
    ("customer_id", "string"),
    ("ip", "string"),
    ("country", "string"),
    ("region", "string"),
    ("city", "string"),
    ("os", "string"),
    ("device", "string"),
    ("browser", "string"),
    ("screen_w", "int"),
    ("language", "string"),
];

fn build_events(
    site: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    before: Option<i64>,
    limit: u32,
    filters: &[Filter],
) -> Result<QueryBuilder<Postgres>, QueryError> {
    check_range(from, to)?;
    if filters.len() > MAX_FILTERS {
        return Err(QueryError::Invalid("at most 20 filters"));
    }
    let mut qb = QueryBuilder::new(concat!(
        "SELECT e.id, json_build_array(e.id, ",
        iso_sql!("e.ts"),
        ", e.name, e.path, e.referrer, e.browser_id, e.session_id, e.customer_id::text, host(c.ip), \
         c.country, c.region, c.city, ",
        os_sql!(),
        ", ",
        device_sql!(),
        ", ",
        browser_sql!(),
        ", c.screen_w, c.language)::text FROM events e \
         LEFT JOIN event_context c ON c.client_id = e.client_id AND c.site = e.site WHERE e.site = "
    ));
    qb.push_bind(site.to_owned())
        .push(" AND e.ts >= ")
        .push_bind(from)
        .push(" AND e.ts < ")
        .push_bind(to);
    if let Some(before) = before {
        // Keyset: strictly older than the last row of the previous page.
        qb.push(" AND (e.ts, e.id) < (SELECT b.ts, b.id FROM events b WHERE b.id = ")
            .push_bind(before)
            .push(")");
    }
    for f in filters {
        if f.dim.session() {
            return Err(QueryError::Invalid(
                "entry and exit page filters are not available for raw events",
            ));
        }
        push_filter(&mut qb, f.dim.sql(), f.op, f.bound()?);
    }
    qb.push(" ORDER BY e.ts DESC, e.id DESC LIMIT ")
        .push_bind(i64::from(limit.clamp(1, MAX_EVENTS_PAGE)) + 1);
    Ok(qb)
}

/// GET /api/insights/events: newest first, \`limit\` (1..=5000) per page.
pub async fn events(
    pool: &PgPool,
    site: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    before: Option<i64>,
    limit: u32,
    filters: &[Filter],
) -> Result<EventPage, QueryError> {
    let qb = build_events(site, from, to, before, limit, filters)?;
    let mut found = rows::<(i64, String)>(pool, qb).await?;
    let limit = limit.clamp(1, MAX_EVENTS_PAGE) as usize;
    let more = found.len() > limit;
    found.truncate(limit);
    let next = more
        .then(|| found.last().map(|(id, _)| id.to_string()))
        .flatten();
    Ok(EventPage {
        columns: EVENT_COLUMNS
            .iter()
            .map(|&(name, value_type)| EventColumn { name, value_type })
            .collect(),
        rows: found
            .into_iter()
            .map(|(_, r)| raw(r))
            .collect::<Result<_, _>>()?,
        next,
    })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    #[serde(rename = "type")]
    pub value_type: &'static str,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Operator {
    pub name: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Meta {
    pub metrics: Vec<Field>,
    pub dimensions: Vec<Field>,
    pub operators: Vec<Operator>,
}

/// GET /api/insights/meta.
pub fn meta() -> Meta {
    Meta {
        metrics: Metric::ALL
            .iter()
            .map(|m| Field {
                name: m.name(),
                label: m.label(),
                value_type: m.kind(),
            })
            .collect(),
        dimensions: Dimension::ALL
            .iter()
            .map(|d| Field {
                name: d.name(),
                label: d.label(),
                value_type: d.kind(),
            })
            .collect(),
        operators: Op::ALL
            .iter()
            .map(|o| Operator {
                name: o.name(),
                label: o.label(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ua;

    fn query(json: &str) -> Result<Query, serde_json::Error> {
        let base = r#""site":"a.test","from":"2026-12-01T00:00:00Z","to":"2026-12-08T00:00:00Z""#;
        serde_json::from_str(&format!("{{{base},{json}}}"))
    }

    fn sql(q: &Query) -> Result<String, QueryError> {
        build(q, MAX_ROWS).map(|(qb, _)| qb.into_string())
    }

    fn invalid<T>(r: Result<T, QueryError>) -> &'static str {
        match r {
            Err(QueryError::Invalid(m)) => m,
            Err(e) => panic!("expected Invalid, got {e:?}"),
            Ok(_) => panic!("expected Invalid, got Ok"),
        }
    }

    #[test]
    fn names_deserialize_to_their_variants() {
        for m in Metric::ALL {
            assert_eq!(
                serde_json::from_str::<Metric>(&format!("\"{}\"", m.name())).unwrap(),
                *m
            );
        }
        for d in Dimension::ALL {
            assert_eq!(
                serde_json::from_str::<Dimension>(&format!("\"{}\"", d.name())).unwrap(),
                *d
            );
        }
        for o in Op::ALL {
            assert_eq!(
                serde_json::from_str::<Op>(&format!("\"{}\"", o.name())).unwrap(),
                *o
            );
        }
    }

    #[test]
    fn sql_labels_match_ua_codes() {
        for code in 0..16 {
            let check = |sql: &str, label: Option<&str>| {
                if let Some(label) = label {
                    assert!(
                        sql.contains(&format!("WHEN {code} THEN '{label}'")),
                        "{label}"
                    );
                }
            };
            check(
                Dimension::Os.sql(),
                ua::Os::from_code(code).map(|v| v.label()),
            );
            check(
                Dimension::Device.sql(),
                ua::Device::from_code(code).map(|v| v.label()),
            );
            check(
                Dimension::Browser.sql(),
                ua::Browser::from_code(code).map(|v| v.label()),
            );
        }
    }

    #[test]
    fn rejects_unknown_names() {
        assert!(query(r#""metrics":["visitors"],"dimensions":["shoe_size"]"#).is_err());
        assert!(query(r#""metrics":["clicks"]"#).is_err());
        assert!(
            query(r#""metrics":["visitors"],"filters":[{"dim":"page","op":"like","value":"x"}]"#)
                .is_err()
        );
        assert!(query(r#""metrics":["visitors"],"granularity":"minute""#).is_err());
        assert_eq!(
            invalid(Filter::parse("page:like:x")),
            "unknown filter operator"
        );
        assert_eq!(
            invalid(Filter::parse("shoe:eq:x")),
            "unknown filter dimension"
        );
        assert_eq!(invalid(Filter::parse("page")), "a filter is dim:op:value");
        let f = Filter::parse("page:contains:/a:b").unwrap();
        assert!(matches!(f.value, Value::Text(ref v) if v == "/a:b"));
    }

    #[test]
    fn validates_shape_and_limits() {
        let long = r#""site":"a.test","from":"2025-01-01T00:00:00Z","to":"2026-02-06T00:00:00Z","metrics":["visitors"]"#;
        let q: Query = serde_json::from_str(&format!("{{{long}}}")).unwrap();
        assert_eq!(invalid(sql(&q)), "the range is limited to 400 days");
        let back = r#""site":"a.test","from":"2026-12-08T00:00:00Z","to":"2026-12-01T00:00:00Z","metrics":["visitors"]"#;
        let q: Query = serde_json::from_str(&format!("{{{back}}}")).unwrap();
        assert_eq!(invalid(sql(&q)), "from must be before to");
        let cases = [
            (r#""metrics":[]"#, "pick at least one metric"),
            (
                r#""metrics":["visitors"],"dimensions":["page","country","os","device"]"#,
                "at most 3 dimensions",
            ),
            (
                r#""metrics":["visitors","visitors"]"#,
                "a metric or dimension is listed twice",
            ),
            (
                r#""metrics":["visitors"],"limit":10001"#,
                "limit is at most 10000",
            ),
            (
                r#""metrics":["visitors"],"sort":{"by":"page","desc":true}"#,
                "sort.by must be one of the query's columns",
            ),
            (
                r#""metrics":["visitors"],"filters":[{"dim":"page","op":"gt","value":3}]"#,
                "gt and lt need a numeric dimension (hour, weekday)",
            ),
            (
                r#""metrics":["visitors"],"filters":[{"dim":"hour","op":"lt","value":"soon"}]"#,
                "gt and lt need a number",
            ),
            (
                r#""metrics":["visitors"],"filters":[{"dim":"page","op":"eq","value":["/a"]}]"#,
                "only the in operator takes a list",
            ),
        ];
        for (json, want) in cases {
            assert_eq!(invalid(sql(&query(json).unwrap())), want, "{json}");
        }
        let q = query(r#""metrics":["visitors"],"limit":100000"#).unwrap();
        assert!(build(&q, MAX_CSV_ROWS).is_ok());
    }

    #[test]
    fn values_are_bound_never_inlined() {
        let evil = "x') OR 1=1; DROP TABLE events; --";
        let q = query(&format!(
            r#""metrics":["visitors"],"dimensions":["page"],"filters":[{{"dim":"page","op":"contains","value":"{evil}"}},{{"dim":"country","op":"in","value":["{evil}"]}}]"#
        ))
        .unwrap();
        let s = sql(&q).unwrap();
        assert!(!s.contains("DROP"), "{s}");
        assert!(s.contains("= ANY($") && s.contains("lower($"), "{s}");
        let ev = build_events("a.test", q.from, q.to, Some(5), 10, &q.filters)
            .unwrap()
            .into_string();
        assert!(!ev.contains("DROP"), "{ev}");
        let f: Funnel = serde_json::from_str(&format!(
            r#"{{"site":"a.test","from":"2026-12-01T00:00:00Z","to":"2026-12-08T00:00:00Z","steps":[{{"kind":"page","value":"{evil}"}},{{"kind":"event","op":"contains","value":"x"}}],"window":60}}"#
        ))
        .unwrap();
        let fs = build_funnel(&f).unwrap().into_string();
        assert!(
            !fs.contains("DROP") && fs.contains("make_interval(secs => $"),
            "{fs}"
        );
    }

    #[test]
    fn joins_and_windows_only_when_needed() {
        let plain =
            sql(&query(r#""metrics":["visitors","pageviews"],"dimensions":["page"]"#).unwrap())
                .unwrap();
        assert!(
            !plain.contains("event_context") && !plain.contains("WINDOW"),
            "{plain}"
        );
        let ctx = sql(&query(
            r#""metrics":["visitors"],"filters":[{"dim":"device","op":"eq","value":"Mobile"}]"#,
        )
        .unwrap())
        .unwrap();
        assert!(
            ctx.contains("LEFT JOIN event_context") && !ctx.contains("WINDOW"),
            "{ctx}"
        );
        let sess = sql(&query(r#""metrics":["bounce_rate"],"dimensions":["entry_page"]"#).unwrap())
            .unwrap();
        assert!(
            sess.contains("WINDOW s AS") && !sess.contains("event_context"),
            "{sess}"
        );
    }

    #[test]
    fn columns_lead_with_time() {
        let q = query(
            r#""metrics":["visitors","bounce_rate"],"dimensions":["hour"],"granularity":"week""#,
        )
        .unwrap();
        let (_, cols) = build(&q, MAX_ROWS).unwrap();
        let got: Vec<_> = cols
            .iter()
            .map(|c| (c.name, c.kind, c.value_type))
            .collect();
        assert_eq!(
            got,
            [
                ("time", "dimension", "time"),
                ("hour", "dimension", "int"),
                ("visitors", "metric", "int"),
                ("bounce_rate", "metric", "float")
            ]
        );
    }

    #[test]
    fn funnel_and_events_validate() {
        let f = |json: &str| -> Funnel {
            serde_json::from_str(&format!(
                r#"{{"site":"a.test","from":"2026-12-01T00:00:00Z","to":"2026-12-08T00:00:00Z",{json}}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            invalid(build_funnel(&f(r#""steps":[{"kind":"page","value":"/"}]"#))),
            "a funnel needs 2 to 8 steps"
        );
        let two = r#""steps":[{"kind":"page","value":"/"},{"kind":"event","value":" "}]"#;
        assert_eq!(
            invalid(build_funnel(&f(two))),
            "every funnel step needs a value"
        );
        let w = r#""steps":[{"kind":"page","value":"/"},{"kind":"event","value":"x"}],"window":0"#;
        assert_eq!(
            invalid(build_funnel(&f(w))),
            "the window is 1 s to 400 days"
        );
        assert!(
            serde_json::from_str::<Step>(r#"{"kind":"page","op":"regex","value":"/"}"#).is_err()
        );
        let (from, to) = (
            "2026-12-01T00:00:00Z".parse().unwrap(),
            "2026-12-08T00:00:00Z".parse().unwrap(),
        );
        let entry = [Filter::parse("entry_page:eq:/").unwrap()];
        assert!(matches!(
            build_events("a.test", from, to, None, 10, &entry),
            Err(QueryError::Invalid(_))
        ));
        assert!(matches!(
            build_events("a.test", to, from, None, 10, &[]),
            Err(QueryError::Invalid(_))
        ));
    }

    #[test]
    fn csv_cells_are_quoted_and_defused() {
        let mut out = String::new();
        for s in ["plain", "a,b", "say \"hi\"", "=HYPERLINK(1)", "-1"] {
            push_csv_text(&mut out, s);
            out.push('|');
        }
        assert_eq!(
            out,
            "plain|\"a,b\"|\"say \"\"hi\"\"\"|\"'=HYPERLINK(1)\"|\"'-1\"|"
        );
    }

    #[test]
    fn meta_lists_everything() {
        let m = serde_json::to_value(meta()).unwrap();
        assert_eq!(m["metrics"].as_array().unwrap().len(), 9);
        assert_eq!(m["dimensions"].as_array().unwrap().len(), 22);
        assert_eq!(
            m["operators"][4],
            serde_json::json!({"name":"in","label":"is any of"})
        );
        assert_eq!(
            m["metrics"][4],
            serde_json::json!({"name":"bounce_rate","label":"Bounce rate","type":"float"})
        );
    }
}
