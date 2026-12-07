// In-memory version of the insights endpoints (docs/insights.md) over the synthetic dataset in data.ts.
import { generate, type Dataset, type Ev } from "./data"

export type Filter = { dim: string; op: string; value: string | number | (string | number)[] }
export type QueryBody = {
  site: string
  from: string
  to: string
  metrics: string[]
  dimensions?: string[]
  filters?: Filter[]
  granularity?: null | "hour" | "day" | "week" | "month"
  sort?: { by: string; desc: boolean } | null
  limit?: number
  offset?: number
}

export const METRICS: [string, string, string][] = [
  ["visitors", "Visitors", "int"],
  ["pageviews", "Pageviews", "int"],
  ["sessions", "Sessions", "int"],
  ["events", "Events", "int"],
  ["bounce_rate", "Bounce rate", "float"],
  ["avg_session_seconds", "Avg. session", "float"],
  ["pages_per_session", "Pages / session", "float"],
  ["conversions", "Conversions", "int"],
  ["revenue_cents", "Revenue", "int"],
]
export const DIMENSIONS: [string, string, string][] = [
  ["page", "Page", "string"], ["entry_page", "Entry page", "string"], ["exit_page", "Exit page", "string"],
  ["referrer", "Referrer", "string"], ["utm_source", "UTM source", "string"], ["utm_medium", "UTM medium", "string"],
  ["utm_campaign", "UTM campaign", "string"], ["utm_term", "UTM term", "string"], ["utm_content", "UTM content", "string"],
  ["country", "Country", "string"], ["region", "Region", "string"], ["city", "City", "string"], ["os", "OS", "string"],
  ["device", "Device", "string"], ["browser", "Browser", "string"], ["browser_version", "Browser version", "string"],
  ["screen", "Screen", "string"], ["language", "Language", "string"], ["event", "Event", "string"], ["hour", "Hour", "int"],
  ["weekday", "Weekday", "int"], ["ip", "IP address", "string"],
]
export const OPERATORS: [string, string][] = [
  ["eq", "is"], ["neq", "is not"], ["contains", "contains"], ["not_contains", "does not contain"], ["in", "is any of"],
  ["gt", "greater than"], ["lt", "less than"],
]

const cache = new Map<string, Dataset>()
export function dataset(site: string): Dataset | null {
  if (site === "shop.example.org") return null
  let d = cache.get(site)
  if (!d) cache.set(site, (d = generate(site === "example.com" ? 7 : 99, site === "example.com" ? 1 : 0.3, Date.now())))
  return d
}

const screen = (w: number) => (w < 576 ? "<576" : w < 768 ? "576-767" : w < 992 ? "768-991" : w < 1200 ? "992-1199" : "1200+")
const iso = (t: number) => new Date(t).toISOString().replace(/\.\d{3}Z$/, "Z")
function bucket(t: number, g: string) {
  const d = new Date(t)
  if (g === "hour") return iso(t - (t % 3_600_000))
  const day = Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate())
  if (g === "day") return iso(day)
  if (g === "week") return iso(day - ((d.getUTCDay() + 6) % 7) * 86_400_000)
  return iso(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), 1))
}

// Value of a dimension for an event; s* dims read the event's session.
function dim(ds: Dataset, e: Ev, name: string, g?: string | null): string | number {
  switch (name) {
    case "time": return bucket(e.ts, g ?? "day")
    case "page": return e.path
    case "entry_page": return ds.ev[ds.sessions[e.si].first].path
    case "exit_page": return ds.ev[ds.sessions[e.si].last].path
    case "event": return e.name
    case "browser_version": return `${e.browser} ${e.bver}`
    case "screen": return screen(e.sw)
    case "hour": return new Date(e.ts).getUTCHours()
    case "weekday": return ((new Date(e.ts).getUTCDay() + 6) % 7) + 1
    default: return (e as unknown as Record<string, string | number>)[name] ?? ""
  }
}

function match(v: string | number, f: Filter) {
  const s = String(v), want = f.value
  switch (f.op) {
    case "eq": return s === String(want)
    case "neq": return s !== String(want)
    case "contains": return s.toLowerCase().includes(String(want).toLowerCase())
    case "not_contains": return !s.toLowerCase().includes(String(want).toLowerCase())
    case "in": return (Array.isArray(want) ? want : String(want).split(",")).map(String).includes(s)
    case "gt": return Number(v) > Number(want)
    case "lt": return Number(v) < Number(want)
  }
  return false
}

type Acc = { key: (string | number)[]; pv: number; ev: number; conv: number; rev: number; bids: Set<string>; sess: number; bounce: number; secs: number; spv: number }
const acc = (key: (string | number)[]): Acc => ({ key, pv: 0, ev: 0, conv: 0, rev: 0, bids: new Set(), sess: 0, bounce: 0, secs: 0, spv: 0 })
function value(a: Acc, m: string): number {
  switch (m) {
    case "visitors": return a.bids.size
    case "pageviews": return a.pv
    case "sessions": return a.sess
    case "events": return a.ev
    case "bounce_rate": return a.sess ? Math.round((a.bounce / a.sess) * 10000) / 10000 : 0
    case "avg_session_seconds": return a.sess ? Math.round(a.secs / a.sess) : 0
    case "pages_per_session": return a.sess ? Math.round((a.spv / a.sess) * 100) / 100 : 0
    case "conversions": return a.conv
    case "revenue_cents": return a.rev
  }
  return 0
}

export function runQuery(q: QueryBody) {
  const t0 = performance.now()
  const dims = [...(q.granularity ? ["time"] : []), ...(q.dimensions ?? [])]
  const columns = [
    ...dims.map((n) => ({ name: n, kind: "dimension", type: n === "time" ? "time" : DIMENSIONS.find((d) => d[0] === n)?.[2] ?? "string" })),
    ...q.metrics.map((n) => ({ name: n, kind: "metric", type: METRICS.find((m) => m[0] === n)?.[2] ?? "int" })),
  ]
  const ds = dataset(q.site)
  const groups = new Map<string, Acc>()
  const total = acc([])
  if (ds) {
    const from = Date.parse(q.from), to = Date.parse(q.to)
    const filters = q.filters ?? []
    const keyOf = (e: Ev) => dims.map((d) => dim(ds, e, d, q.granularity))
    const group = (key: (string | number)[]) => {
      const k = key.join("\u0000")
      let a = groups.get(k)
      if (!a) groups.set(k, (a = acc(key)))
      return a
    }
    const ok = (e: Ev) => filters.every((f) => match(dim(ds, e, f.dim), f))
    for (const e of ds.ev) {
      if (e.ts < from || e.ts >= to || !ok(e)) continue
      const a = group(keyOf(e))
      for (const x of [a, total]) {
        x.ev++
        if (e.name === "pageview") x.pv++
        if (e.name === "order") (x.conv++, (x.rev += e.revenue))
        x.bids.add(e.bid)
      }
    }
    // Session metrics: the session takes the dimension values of its first event.
    for (const s of ds.sessions) {
      const e = ds.ev[s.first]
      if (e.ts < from || e.ts >= to || !ok(e)) continue
      for (const x of [group(keyOf(e)), total]) {
        x.sess++
        x.spv += s.pageviews
        x.secs += s.seconds
        if (s.pageviews <= 1) x.bounce++
      }
    }
  }
  let rows = [...groups.values()].filter((a) => a.ev > 0 || a.sess > 0).map((a) => [...a.key, ...q.metrics.map((m) => value(a, m))])
  const sort = q.sort ?? (dims[0] === "time" ? { by: "time", desc: false } : { by: q.metrics[0], desc: true })
  const i = Math.max(0, columns.findIndex((c) => c.name === sort.by))
  const dir = sort.desc ? -1 : 1
  rows.sort((a, b) => (a[i] < b[i] ? -dir : a[i] > b[i] ? dir : 0))
  const total_rows = rows.length
  const offset = q.offset ?? 0
  rows = rows.slice(offset, offset + Math.min(q.limit ?? 100, 100_000))
  const totals = [...dims.map(() => null), ...q.metrics.map((m) => value(total, m))]
  return { columns, rows, total_rows, totals, elapsed_ms: Math.max(1, Math.round(performance.now() - t0)) }
}

export function toCsv(r: ReturnType<typeof runQuery>) {
  const cell = (v: unknown) => (/[",\n]/.test(String(v)) ? `"${String(v).replace(/"/g, '""')}"` : String(v ?? ""))
  return [r.columns.map((c) => c.name), ...r.rows].map((row) => row.map(cell).join(",")).join("\n") + "\n"
}

export const EVENT_COLUMNS = ["id", "ts", "name", "path", "referrer", "browser_id", "session_id", "customer_id", "ip", "country", "region", "city", "os", "device", "browser", "screen_w", "language"]
// What the workspace's IP mode leaves of an address; every 11th event comes without consent and never has one.
export function storedIp(e: Ev, mode: string) {
  if (mode === "off" || e.id % 11 === 0) return null
  return mode === "truncated" ? e.ip.replace(/\.\d+$/, ".0") : e.ip
}
// Keyset pages over raw events, newest first.
export function rawEvents(site: string, from: string, to: string, before: string | null, limit: number, ipMode = "full", filters: Filter[] = []) {
  const ds = dataset(site)
  const columns = EVENT_COLUMNS.map((name) => ({ name, type: name === "id" || name === "screen_w" ? "int" : name === "ts" ? "time" : "string" }))
  if (!ds) return { columns, rows: [], next: null }
  const lo = Date.parse(from), hi = Date.parse(to), b = before ? Number(before) : Infinity
  const rows: unknown[][] = []
  let i = ds.ev.length - 1
  while (i >= 0 && (ds.ev[i].id >= b || ds.ev[i].ts >= hi)) i--
  for (; i >= 0 && rows.length < limit; i--) {
    const e = ds.ev[i]
    if (e.ts < lo) break
    if (!filters.every((f) => match(dim(ds, e, f.dim), f))) continue
    rows.push([e.id, iso(e.ts), e.name, e.path, e.referrer, e.bid, e.sid, e.cid, storedIp(e, ipMode), e.country, e.region, e.city, e.os, e.device, e.browser, e.sw, e.language])
  }
  const next = rows.length === limit && i >= 0 && ds.ev[i].ts >= lo ? String(rows[rows.length - 1][0]) : null
  return { columns, rows, next }
}

// Recent activity that drifts every 5 s so the realtime view has something to move.
// The tail is a fake event every 2.5 s: event n always has the same content, so old rows stay put as new ones arrive.
export function realtime(site: string, now = Date.now()) {
  const ds = dataset(site)
  const minute = Math.floor(now / 60_000), tick = Math.floor(now / 5000)
  const wave = (m: number) => Math.round(9 + 5 * Math.sin(m / 7) + ((m * 7919) % 11) - 5)
  const minutes = Array.from({ length: 30 }, (_, k) => ({ t: iso((minute - 29 + k) * 60_000), pageviews: ds ? Math.max(0, wave(minute - 29 + k)) : 0 }))
  // The current minute is still filling up.
  if (ds) minutes[29].pageviews = Math.round((minutes[29].pageviews * (now % 60_000)) / 60_000)
  const top = (dim: string) => {
    if (!ds) return []
    let base = tops.get(site + dim)
    if (!base) tops.set(site + dim, (base = runQuery({ site, from: iso(now - 7 * 86_400_000), to: iso(now + 60_000), metrics: ["visitors"], dimensions: [dim], limit: 10 }).rows))
    return base
      .map(([key, n], i) => ({ key: String(key), count: Math.max(1, Math.round((Number(n) / 90) * (1 + 0.3 * Math.sin(tick / 3 + i * 1.3)))) }))
      .sort((a, b) => b.count - a.count)
  }
  const recent = []
  for (let k = 0, n = Math.floor(now / 2500); ds && k < 30; k++, n--) {
    const e = ds.ev[(n * 7919) % ds.ev.length]
    recent.push({ id: n, ts: iso(n * 2500), name: e.name, path: e.path, referrer: e.referrer, country: e.country, city: e.city })
  }
  const v5 = ds ? 11 + Math.round(4 * Math.sin(tick / 9)) + (tick % 3) : 0
  return {
    visitors_5m: v5,
    visitors_30m: ds ? v5 * 4 + 9 + Math.round(3 * Math.sin(tick / 17)) : 0,
    pageviews_30m: minutes.reduce((s, m) => s + m.pageviews, 0),
    minutes,
    pages: top("page"),
    countries: top("country"),
    referrers: top("referrer"),
    recent,
  }
}
const tops = new Map<string, unknown[][]>()

type Step = { kind: "page" | "event"; op?: "eq" | "contains"; value: string }
// Without a window a session counts for step k when it reached steps 1..k in order; with a window (seconds)
// the same holds per visitor, within that time of their first step.
export function funnel(site: string, from: string, to: string, steps: Step[], window: number | null = null) {
  const ds = dataset(site)
  const reached = new Array(steps.length).fill(0)
  const hit = (e: Ev, s: Step) => {
    const v = s.kind === "page" ? (e.name === "pageview" ? e.path : null) : e.name
    return v !== null && (s.op === "contains" ? v.includes(s.value) : v === s.value)
  }
  if (ds) {
    const lo = Date.parse(from), hi = Date.parse(to)
    const progress = new Map<string | number, { k: number; t0: number }>()
    for (const e of ds.ev) {
      if (e.ts < lo || e.ts >= hi) continue
      const id = window ? e.bid : e.si
      const p = progress.get(id) ?? { k: 0, t0: e.ts }
      if (p.k >= steps.length || (window && p.k > 0 && e.ts - p.t0 > window * 1000)) continue
      if (hit(e, steps[p.k])) {
        if (p.k === 0) p.t0 = e.ts
        reached[p.k++]++
        progress.set(id, p)
      }
    }
  }
  return {
    steps: steps.map((s, k) => ({
      label: `${s.kind === "page" ? "Page" : "Event"} ${s.op === "contains" ? "contains" : "is"} ${s.value}`,
      sessions: reached[k],
      conversion: reached[0] ? Math.round((reached[k] / reached[0]) * 10000) / 10000 : 0,
      dropoff: k ? reached[k - 1] - reached[k] : 0,
    })),
  }
}

export const meta = (ipStored: boolean) => ({
  metrics: METRICS.map(([name, label, type]) => ({ name, label, type })),
  dimensions: DIMENSIONS.filter(([n]) => ipStored || n !== "ip").map(([name, label, type]) => ({ name, label, type })),
  operators: OPERATORS.map(([name, label]) => ({ name, label })),
})
