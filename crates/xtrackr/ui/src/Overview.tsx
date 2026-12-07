// Overview: KPI strip, main time series with the previous period, and six top-N tables that add filters on click.
import { useState } from "react"
import { api, ApiError, type Query, type QueryResult, type Report } from "./api"
import type { View } from "./App"
import { Sparkline, TimeChart } from "./Chart"
import { DataGrid, type GridColumn, type GridRow } from "./DataGrid"
import { colType, day, delta, label, longDay, metricText, percent, short, stamp } from "./fmt"
import { href, onLink } from "./route"
import { AddSite } from "./Settings"
import { Split } from "./Split"
import { addFilter, filtersOf, granularityFor, previous, runQuery, setParams, stampOf, useData, type Range } from "./state"
import { GeoCredit, Pane, Seg } from "./ui"

const KPIS = ["visitors", "pageviews", "sessions", "bounce_rate", "avg_session_seconds", "conversions", "revenue_cents"] as const
// Metrics where a rise is bad news.
const LOWER_IS_BETTER = new Set(["bounce_rate"])

type Top = { dim: string; metric: string; title: string }
const TOPS: Top[] = [
  { dim: "page", metric: "pageviews", title: "Pages" },
  { dim: "referrer", metric: "visitors", title: "Referrers" },
  { dim: "utm_source", metric: "visitors", title: "UTM sources" },
  { dim: "country", metric: "visitors", title: "Countries" },
  { dim: "device", metric: "visitors", title: "Devices" },
  { dim: "os", metric: "visitors", title: "OS" },
  { dim: "browser", metric: "visitors", title: "Browsers" },
  { dim: "event", metric: "events", title: "Events" },
]
const TECH = [["device", "Device"], ["os", "OS"], ["browser", "Browser"]] as const

type Data = {
  // time + KPI metric columns, one row per bucket (gaps filled), and the previous period aligned by index
  series: (number | string | null)[][]
  prevSeries: (number | null)[][]
  totals: (number | null)[]
  prevTotals: (number | null)[]
  tops: Record<string, { rows: GridRow[]; total: number } | null>
  insights: boolean
}

// Buckets in [from, to) for hour/day granularity; week buckets come as returned.
function buckets(r: Range, g: Query["granularity"]) {
  const step = g === "hour" ? 3_600_000 : 86_400_000
  const out: string[] = []
  for (let t = Date.parse(r.from); t < Date.parse(r.to); t += step) out.push(new Date(t).toISOString().replace(/\.\d{3}Z$/, "Z"))
  return out
}
function fill(res: QueryResult, r: Range, g: Query["granularity"]) {
  if (g === "week") return res.rows as (number | string | null)[][]
  const by = new Map(res.rows.map((row) => [String(row[0]), row as (number | string | null)[]]))
  return buckets(r, g).map((t) => by.get(t) ?? [t, ...KPIS.map(() => 0)])
}

async function loadInsights(site: string, range: Range, filters: ReturnType<typeof filtersOf>): Promise<Data> {
  const g = granularityFor(range)
  const prev = previous(range)
  const q = (r: Range, extra: Partial<Query>): Query => ({
    site,
    from: stampOf(r.from),
    to: stampOf(r.to),
    metrics: [...KPIS],
    dimensions: [],
    filters,
    granularity: null,
    sort: null,
    limit: 1000,
    ...extra,
  })
  const [cur, before, ...tops] = await Promise.all([
    runQuery(q(range, { granularity: g })),
    runQuery(q(prev, { granularity: g })),
    ...TOPS.map((t) => runQuery(q(range, { metrics: [t.metric], dimensions: [t.dim], sort: { by: t.metric, desc: true }, limit: 100 }))),
  ])
  return {
    series: fill(cur, range, g),
    prevSeries: fill(before, prev, g).map((r) => r.slice(1) as (number | null)[]),
    totals: cur.totals.slice(1),
    prevTotals: before.totals.slice(1),
    tops: Object.fromEntries(TOPS.map((t, i) => [t.dim, { rows: tops[i].rows, total: Number(tops[i].totals[1]) || 0 }])),
    insights: true,
  }
}

// Servers built without the insights module only have /api/report: no filters, bounce, session length, geo or tech.
async function loadReport(site: string, range: Range): Promise<Data> {
  const r = await api<Report>(`/api/report?site=${encodeURIComponent(site)}&from=${range.from}&to=${range.to}`)
  const byDay = new Map(r.days.map((d) => [d.day, d]))
  const series = buckets(range, "day").map((t) => {
    const d = byDay.get(t.slice(0, 10))
    return [t, d?.visitors ?? 0, d?.pageviews ?? 0, d?.sessions ?? 0, null, null, d?.conversions ?? 0, null]
  })
  const tot = (x: Report["totals"]) => [x.visitors, x.pageviews, x.sessions, null, null, x.conversions, x.revenue_cents]
  const top = (rows: { key: string; count: number }[]) => ({ rows: rows.map((x) => [x.key, x.count]), total: rows.reduce((s, x) => s + x.count, 0) })
  return {
    series,
    prevSeries: [],
    totals: tot(r.totals),
    prevTotals: tot(r.previous),
    tops: { page: top(r.pages), referrer: top(r.referrers), utm_source: top(r.utm_sources), event: top(r.events), country: null, device: null, os: null, browser: null },
    insights: false,
  }
}

export function Overview({ ctx, ws, site, range, params }: View) {
  const filters = filtersOf(params)
  const metric = (KPIS as readonly string[]).includes(params.get("k") ?? "") ? params.get("k")! : "visitors"
  const [tech, setTech] = useState<string>("device")
  const key = site ? JSON.stringify(["overview", site, range.from, range.to, filters]) : null
  const { data, loading, error } = useData<Data>(key, () =>
    loadInsights(site!, range, filters).catch((e) => {
      if (e instanceof ApiError && e.status === 404 && filters.length === 0) return loadReport(site!, range)
      throw e
    }),
  )

  if (!ws)
    return (
      <Empty title="No workspace yet">
        <a className="button" href={href("settings", {})} onClick={onLink}>
          Create one in Settings
        </a>
      </Empty>
    )
  if (!site)
    return (
      <Empty title={`${ws.name} has no sites yet`}>
        {ws.role === "owner" ? <AddSite ctx={ctx} ws={ws} onAdded={(host) => setParams({ site: host })} /> : <p className="muted">Ask an owner to add one.</p>}
      </Empty>
    )
  if (error && !data) return <Empty title="Could not load the overview"><p className="error">{error}</p></Empty>
  if (!data) return <div className="overview loading" aria-busy="true" />

  const k = KPIS.indexOf(metric as (typeof KPIS)[number])
  const nothing = data.totals[0] === 0 && data.totals[1] === 0
  const g = granularityFor(range)
  const tick = (t: string) => (g === "hour" ? t.slice(11, 16) : day(t))
  const points = data.series.map((r) => ({ t: String(r[0]), v: Number(r[k + 1]) || 0 }))
  const compare = data.prevSeries.length ? data.prevSeries.map((r) => Number(r[k]) || 0) : undefined

  return (
    <div className={"overview" + (loading ? " loading" : "")} aria-busy={loading}>
      <div className="kpis" role="list" aria-label="Key metrics">
        {KPIS.map((m, i) => {
          const v = data.totals[i]
          const d = v == null || data.prevTotals[i] == null ? null : delta(v, data.prevTotals[i]!)
          const good = d !== null && d !== 0 && d > 0 !== LOWER_IS_BETTER.has(m)
          return (
            <button key={m} type="button" role="listitem" className="kpi" aria-pressed={m === metric} onClick={() => setParams({ k: m === "visitors" ? undefined : m }, { replace: true })}>
              <span className="kpi-label">{label(m)}</span>
              <span className="kpi-value">{v == null ? "–" : metricText(m, v)}</span>
              <span className="kpi-foot">
                <span className={"kpi-delta " + (d === null || d === 0 ? "" : good ? "pos" : "neg")}>
                  {d === null ? "no prior data" : `${d > 0 ? "+" : d < 0 ? "−" : "±"}${percent(Math.abs(d))}`}
                </span>
                {v != null && <Sparkline values={data.series.map((r) => Number(r[i + 1]) || 0)} />}
              </span>
            </button>
          )
        })}
      </div>
      {nothing && (
        <p className="banner">
          No data in this range for {site}.{" "}
          <a className="text-link" href={href("settings", { w: ws.id, install: site })} onClick={onLink}>
            View install snippet
          </a>
        </p>
      )}
      <Split id="overview" dir="column" initial={0.4} min={140}>
        <Pane
          title={`${label(metric)} per ${g === "hour" ? "hour" : g === "week" ? "week" : "day"}`}
          actions={
            <span className="legend">
              <span>
                <i className="sw" />
                {range.from} – {new Date(Date.parse(range.to) - 86_400_000).toISOString().slice(0, 10)}
              </span>
              {compare && (
                <span>
                  <i className="sw cmp" />
                  Previous {range.days} {range.days === 1 ? "day" : "days"}
                </span>
              )}
            </span>
          }
        >
          <TimeChart
            points={points}
            compare={compare}
            name={label(metric)}
            label={`${label(metric)} per ${g}`}
            format={(v) => metricText(metric, v)}
            axis={(v) => (metric === "bounce_rate" ? percent(v).replace(".0%", "%") : metric === "revenue_cents" ? short(v / 100) : metric === "avg_session_seconds" ? `${Math.round(v / 60)}m` : short(v))}
            tickLabel={tick}
            tipLabel={(t) => (g === "hour" ? stamp(t).slice(0, 16) : longDay(t))}
          />
        </Pane>
        <div className="tops">
          {TOPS.filter((t) => !["os", "browser"].includes(t.dim)).map((t) => {
            const dim = t.dim === "device" ? tech : t.dim
            const top = TOPS.find((x) => x.dim === dim)!
            return (
              <Pane
                key={t.dim}
                title={t.dim === "device" ? "Technology" : t.title}
                actions={t.dim === "device" ? <Seg label="Technology" value={tech} options={TECH} onChange={setTech} /> : undefined}
                className={dim === "country" && data.tops.country ? "with-credit" : undefined}
              >
                <TopTable dim={dim} metric={top.metric} data={data.tops[dim]} />
                {dim === "country" && data.tops.country && <GeoCredit />}
              </Pane>
            )
          })}
        </div>
      </Split>
    </div>
  )
}

function TopTable({ dim, metric, data }: { dim: string; metric: string; data: { rows: GridRow[]; total: number } | null }) {
  if (!data) return <p className="muted pad">Needs the insights module on the server.</p>
  const columns: GridColumn[] = [
    { key: dim, label: label(dim), type: colType(dim), width: 160 },
    { key: metric, label: label(metric), type: "int", width: 92 },
    { key: "share", label: "Share", type: "percent", bar: true, width: 84 },
  ]
  const rows = data.rows.map((r) => [r[0], r[1], data.total ? Number(r[1]) / data.total : 0])
  return (
    <DataGrid
      className="compact"
      fit
      label={label(dim)}
      columns={columns}
      rows={rows}
      onRowClick={(row) => addFilter({ dim, op: "eq", value: String(row[0]) })}
      empty="No data"
    />
  )
}

function Empty({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="empty">
      <h2>{title}</h2>
      {children}
    </section>
  )
}
