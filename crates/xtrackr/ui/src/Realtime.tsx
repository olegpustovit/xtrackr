// Realtime: who is on the site right now. Polls every 5 s while the tab is visible and keeps unchanged rows
// as the same objects, so the grids skip re-rendering them.
import { useEffect, useState } from "react"
import { api, message, type Row } from "./api"
import type { View } from "./App"
import { useSize } from "./Chart"
import { DataGrid, type GridColumn, type GridRow } from "./DataGrid"
import { count, stamp } from "./fmt"
import { addFilter } from "./state"
import { GeoCredit, NoSite, Pane } from "./ui"

export type Live = {
  visitors_5m: number
  visitors_30m?: number
  pageviews_30m: number
  minutes: { t: string; pageviews: number }[]
  pages: Row[]
  referrers: Row[]
  countries: Row[]
  recent?: { id: number; ts: string; name: string; path: string; country?: string }[]
}
type Model = { live: Live; pages: GridRow[]; referrers: GridRow[]; countries: GridRow[]; recent: GridRow[] }

export const POLL_MS = 5000

// Same position and same values: keep the old row object. Nothing changed: keep the old array.
export function reuse(prev: readonly GridRow[] | undefined, next: GridRow[]): readonly GridRow[] {
  if (!prev) return next
  const out = next.map((r, i) => (prev[i]?.length === r.length && r.every((v, k) => v === prev[i][k]) ? prev[i] : r))
  return out.length === prev.length && out.every((r, i) => r === prev[i]) ? prev : out
}
const top = (rows: Row[]) => rows.map((r) => [r.key, r.count])
const model = (live: Live, p?: Model): Model => ({
  live,
  pages: reuse(p?.pages, top(live.pages)) as GridRow[],
  referrers: reuse(p?.referrers, top(live.referrers)) as GridRow[],
  countries: reuse(p?.countries, top(live.countries)) as GridRow[],
  recent: reuse(p?.recent, (live.recent ?? []).map((e) => [e.ts, e.name, e.path, e.country ?? ""])) as GridRow[],
})

function useLive(site: string | undefined) {
  const [s, setS] = useState<{ site?: string; m?: Model; error: string; at: number }>({ error: "", at: 0 })
  const [hidden, setHidden] = useState(document.hidden)
  useEffect(() => {
    if (!site) return
    let timer = 0, busy = false, live = true
    const tick = () => {
      clearTimeout(timer)
      if (!live || document.hidden || busy) return
      busy = true
      api<Live>("/api/insights/realtime?site=" + encodeURIComponent(site))
        .then(
          (d) => live && setS((p) => ({ site, m: model(d, p.site === site ? p.m : undefined), error: "", at: Date.now() })),
          (e) => live && setS((p) => ({ ...p, error: message(e) })),
        )
        .finally(() => {
          busy = false
          if (live && !document.hidden) timer = window.setTimeout(tick, POLL_MS)
        })
    }
    const vis = () => {
      setHidden(document.hidden)
      if (document.hidden) clearTimeout(timer)
      else tick()
    }
    tick()
    document.addEventListener("visibilitychange", vis)
    return () => {
      live = false
      clearTimeout(timer)
      document.removeEventListener("visibilitychange", vis)
    }
  }, [site])
  return { ...s, m: s.site === site ? s.m : undefined, hidden }
}

const col = (key: string, label: string, type?: GridColumn["type"]): GridColumn[] => [
  { key, label, type, width: 180 },
  { key: "n", label: "Visitors", type: "int", bar: true, width: 128 },
]
const PAGES = col("page", "Page")
const REFS = col("referrer", "Referrer")
const COUNTRIES = col("country", "Country", "country")
const RECENT: GridColumn[] = [
  { key: "ts", label: "Time (UTC)", type: "time" },
  { key: "event", label: "Event", width: 120 },
  { key: "page", label: "Page", width: 200 },
  { key: "country", label: "Country", type: "country", width: 150 },
]

export function Realtime({ site }: View) {
  const { m, error, at, hidden } = useLive(site)
  if (!site) return <NoSite />
  const live = m?.live
  const table = (dim: string, columns: GridColumn[], rows: GridRow[] | undefined) => (
    <DataGrid className="compact" fit label={columns[0].label} columns={columns} rows={rows ?? []} onRowClick={(r) => addFilter({ dim, op: "eq", value: String(r[0]) })} empty={live ? "Nobody right now" : ""} />
  )
  const num = (v: number | undefined) => (v == null ? "–" : count(v))
  return (
    <div className="realtime">
      <div className="rt-top">
        <div className="kpis rt-kpis" role="list" aria-label="Right now">
          <Kpi label="Visitors, last 5 min" value={num(live?.visitors_5m)} />
          <Kpi label="Visitors, last 30 min" value={num(live?.visitors_30m)} />
          <Kpi label="Pageviews, last 30 min" value={num(live?.pageviews_30m)} />
        </div>
        <Pane
          title="Pageviews per minute"
          actions={
            <span className="status" role="status">
              {error ? <span className="error">{error}</span> : hidden ? <span>Paused</span> : at ? <span><i className="live-dot" aria-hidden="true" />Live, updated {stamp(new Date(at).toISOString()).slice(11)}</span> : <span>Loading…</span>}
            </span>
          }
        >
          <Minutes minutes={live?.minutes ?? []} />
        </Pane>
      </div>
      <div className="tops rt-tables">
        <Pane title="Current pages">{table("page", PAGES, m?.pages)}</Pane>
        <Pane title="Referrers">{table("referrer", REFS, m?.referrers)}</Pane>
        <Pane title="Countries" className="with-credit">
          {table("country", COUNTRIES, m?.countries)}
          <GeoCredit />
        </Pane>
        <Pane title="Recent events">
          <DataGrid fit label="Recent events" columns={RECENT} rows={m?.recent ?? []} empty={live ? "No events yet" : ""} />
        </Pane>
      </div>
    </div>
  )
}

const Kpi = ({ label, value }: { label: string; value: string }) => (
  <div className="kpi" role="listitem">
    <span className="kpi-label">{label}</span>
    <span className="rt-num">{value}</span>
  </div>
)

// One bar per minute, oldest left; the last bar is the minute still in progress.
function Minutes({ minutes }: { minutes: Live["minutes"] }) {
  const [ref, { w, h }] = useSize<HTMLDivElement>()
  const max = Math.max(1, ...minutes.map((m) => m.pageviews))
  const n = minutes.length || 30, axis = 16, top = 4
  const bw = (w - 16) / n
  const bh = (v: number) => Math.max(v ? 1 : 0, ((h - axis - top) * v) / max)
  return (
    <div className="chart" ref={ref} role="img" aria-label={`Pageviews per minute, last 30 minutes, peak ${max}`}>
      {w > 0 && (
        <svg width={w} height={h} aria-hidden="true">
          <line className="grid" x1={8} x2={w - 8} y1={h - axis + 0.5} y2={h - axis + 0.5} />
          {minutes.map((m, i) => (
            <rect key={i} className={"bar" + (i === n - 1 ? " now" : "")} x={8 + i * bw + 1.5} y={h - axis - bh(m.pageviews)} width={Math.max(1, bw - 3)} height={bh(m.pageviews)}>
              <title>{`${m.t.slice(11, 16)} UTC: ${m.pageviews} pageviews`}</title>
            </rect>
          ))}
          {[[0, "−30 min"], [n / 2, "−15 min"], [n, "now"]].map(([i, t]) => (
            <text key={t} className="tick" x={8 + Number(i) * bw} y={h - 4} textAnchor={i === 0 ? "start" : i === n ? "end" : "middle"}>
              {t}
            </text>
          ))}
          <line className="grid" x1={8} x2={w - 8} y1={top + 0.5} y2={top + 0.5} />
          <text className="tick" x={w - 8} y={top + 12} textAnchor="end">
            {max}/min
          </text>
        </svg>
      )}
    </div>
  )
}
