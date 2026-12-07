use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

use super::{CHECKOUT_SITE, Mode, SITE, simulation::Step};

pub(super) struct Truth(PgConnection);

#[derive(Serialize)]
pub(super) struct Metrics {
    pub true_events: i64,
    persisted_events: i64,
    rq1: Attribution,
    rq2: Deduplication,
}

#[derive(Serialize)]
struct Attribution {
    first_touch_linked_orders: i64,
    first_touch_share: Option<f64>,
    ordering_users: i64,
    mean_ordering_user_event_share: Option<f64>,
    wrong_merges: i64,
}

#[derive(Serialize)]
struct Deduplication {
    true_orders: i64,
    canonical_order_rows: i64,
    duplicate_order_rows: i64,
    dropped_true_orders: i64,
    unexpected_order_rows: i64,
}

impl Truth {
    pub async fn prepare(pool: &PgPool, reset: bool) -> Result<(Self, i64)> {
        // A dedicated connection owns both the temporary tables and the replay lock.
        let mut connection = pool.acquire().await?.detach();
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(730196213566726191)")
            .fetch_one(&mut connection)
            .await?;
        ensure!(locked, "another replay is using this database");
        let mut tx = connection.begin().await?;
        if reset {
            sqlx::query("TRUNCATE TABLE events, orders, browser_customers, identifiers, customers RESTART IDENTITY")
                .execute(&mut *tx).await.context("reset xtrackr tables")?;
        } else {
            let occupied: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM events)
                OR EXISTS (SELECT 1 FROM orders)
                OR EXISTS (SELECT 1 FROM browser_customers)
                OR EXISTS (SELECT 1 FROM identifiers)
                OR EXISTS (SELECT 1 FROM customers)",
            )
            .fetch_one(&mut *tx)
            .await?;
            ensure!(
                !occupied,
                "xtrackr tables contain data, use a dedicated empty database or pass --reset"
            );
        }
        let tenant_id = sqlx::query_scalar!(
            r#"WITH existing AS (
                SELECT t.id FROM sites s JOIN tenants t ON t.id = s.tenant_id
                WHERE s.host = $1 AND t.name = 'Replay'
            ), created AS (
                INSERT INTO tenants (name, created_at)
                SELECT 'Replay', now() WHERE NOT EXISTS (SELECT 1 FROM existing)
                RETURNING id
            )
            SELECT id AS "id!" FROM existing UNION ALL SELECT id FROM created"#,
            SITE,
        )
        .fetch_one(&mut *tx)
        .await?;
        let hosts = [SITE, CHECKOUT_SITE];
        sqlx::query!(
            "INSERT INTO sites (host, tenant_id, created_at)
             SELECT host, $1, now() FROM unnest($2::text[]) AS host
             ON CONFLICT (host) DO NOTHING",
            tenant_id,
            &hosts as _,
        )
        .execute(&mut *tx)
        .await?;
        let registered = sqlx::query_scalar!(
            r#"SELECT count(*) AS "count!" FROM sites WHERE tenant_id = $1 AND host = ANY($2)"#,
            tenant_id,
            &hosts as _,
        )
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            registered == 2,
            "replay sites belong to a different workspace"
        );
        tx.commit().await?;
        sqlx::raw_sql(
            "CREATE TEMP TABLE replay_users (id bigint PRIMARY KEY);
            CREATE TEMP TABLE replay_truth (
                client_id uuid PRIMARY KEY,
                true_user bigint NOT NULL,
                ordinal bigint NOT NULL,
                order_id text UNIQUE,
                browser_id uuid,
                login_browser_id uuid
            );",
        )
        .execute(&mut connection)
        .await
        .context("create replay ground truth tables")?;
        Ok((Self(connection), tenant_id))
    }

    pub async fn remember(&mut self, user: i64, steps: &[Step]) -> Result<()> {
        let clients: Vec<Uuid> = steps.iter().map(|step| step.event.client_id).collect();
        let orders: Vec<Option<&str>> = steps
            .iter()
            .map(|step| step.event.order_id.as_deref())
            .collect();
        let browsers: Vec<Option<Uuid>> = steps.iter().map(|step| step.event.browser_id).collect();
        let login_browsers: Vec<Option<Uuid>> = steps.iter().map(|step| step.login).collect();
        sqlx::query("WITH session AS (INSERT INTO replay_users VALUES ($1) RETURNING id)
            INSERT INTO replay_truth (client_id, true_user, ordinal, order_id, browser_id, login_browser_id)
            SELECT client_id, session.id, ordinal, order_id, browser_id, login_browser_id
            FROM session CROSS JOIN UNNEST($2::uuid[], $3::text[], $4::uuid[], $5::uuid[]) WITH ORDINALITY
                AS t(client_id, order_id, browser_id, login_browser_id, ordinal)")
            .bind(user).bind(&clients).bind(&orders).bind(&browsers).bind(&login_browsers)
            .execute(&mut self.0).await?;
        Ok(())
    }

    pub async fn measure(&mut self, tenant_id: i64, mode: Mode) -> Result<Metrics> {
        sqlx::raw_sql("ANALYZE replay_truth")
            .execute(&mut self.0)
            .await?;
        let (true_events, persisted_events, linked, true_orders, ordering_users, mean_share, drops, duplicates) =
            sqlx::query_as::<_, (i64, i64, i64, i64, i64, Option<f64>, i64, i64)>(
                "WITH observed_events AS MATERIALIZED (
                    SELECT t.true_user, t.ordinal, e.client_id,
                        CASE WHEN $1 THEN e.customer_id::text ELSE e.browser_id::text END AS identity
                    FROM replay_truth t LEFT JOIN events e USING (client_id)
                ), event_counts AS (
                    SELECT true_user, identity, count(*) AS events
                    FROM observed_events WHERE identity IS NOT NULL GROUP BY true_user, identity
                ), user_totals AS (
                    SELECT true_user, count(*) AS events FROM observed_events GROUP BY true_user
                ), observed_orders AS (
                    SELECT t.true_user, t.order_id, count(o.order_id) AS rows,
                        CASE WHEN $1 THEN max(o.customer_id)::text ELSE max(o.browser_id::text) END AS identity
                    FROM replay_truth t LEFT JOIN orders o ON o.site = $2 AND o.order_id = t.order_id
                    WHERE t.order_id IS NOT NULL GROUP BY t.true_user, t.order_id
                ), per_user AS (
                    SELECT o.true_user, count(*) AS orders,
                        count(*) FILTER (WHERE o.identity = first.identity) AS linked,
                        avg(coalesce(c.events, 0)::float8 / totals.events) AS event_share,
                        count(*) FILTER (WHERE o.rows = 0) AS drops,
                        sum(greatest(o.rows - 1, 0)) AS duplicates
                    FROM observed_orders o
                    JOIN user_totals totals USING (true_user)
                    JOIN observed_events first ON first.true_user = o.true_user AND first.ordinal = 1
                    LEFT JOIN event_counts c ON c.true_user = o.true_user AND c.identity = o.identity
                    GROUP BY o.true_user
                )
                SELECT (SELECT count(*) FROM observed_events),
                    (SELECT count(client_id) FROM observed_events),
                    coalesce(sum(linked), 0)::bigint, coalesce(sum(orders), 0)::bigint,
                    count(*), avg(event_share), coalesce(sum(drops), 0)::bigint,
                    coalesce(sum(duplicates), 0)::bigint
                FROM per_user",
            ).bind(mode == Mode::Fpta).bind(SITE).fetch_one(&mut self.0).await.context("measure replay attribution")?;
        let (canonical_order_rows, unexpected_order_rows): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE t.order_id IS NULL)
            FROM orders o LEFT JOIN replay_truth t ON o.site = $1 AND o.order_id = t.order_id",
        )
        .bind(SITE)
        .fetch_one(&mut self.0)
        .await?;
        let wrong_merges = sqlx::query_scalar(
            "SELECT count(*) FROM (
                SELECT customer_id FROM (
                    SELECT bc.customer_id, t.true_user FROM replay_truth t
                    JOIN browser_customers bc ON bc.tenant_id = $2
                       AND bc.browser_id IN (t.browser_id, t.login_browser_id)
                    UNION ALL
                    SELECT e.customer_id, t.true_user FROM replay_truth t JOIN events e USING (client_id)
                    UNION ALL
                    SELECT o.customer_id, t.true_user FROM replay_truth t JOIN orders o ON o.site = $1 AND o.order_id = t.order_id
                ) attribution WHERE customer_id IS NOT NULL
                GROUP BY customer_id HAVING min(true_user) <> max(true_user)
            ) merged",
        ).bind(SITE).bind(tenant_id).fetch_one(&mut self.0).await?;
        Ok(Metrics {
            true_events,
            persisted_events,
            rq1: Attribution {
                first_touch_linked_orders: linked,
                first_touch_share: (true_orders != 0).then(|| linked as f64 / true_orders as f64),
                ordering_users,
                mean_ordering_user_event_share: mean_share,
                wrong_merges,
            },
            rq2: Deduplication {
                true_orders,
                canonical_order_rows,
                duplicate_order_rows: duplicates,
                dropped_true_orders: drops,
                unexpected_order_rows,
            },
        })
    }
}
