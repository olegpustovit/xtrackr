// URL-held view state (site, range, filters) and a small cached data hook.
import { useEffect, useState } from "react"
import { api, message, type Filter, type Query, type QueryResult } from "./api"
import { BASE, navigate } from "./route"

const iso = (t: number) => new Date(t).toISOString().slice(0, 10)
const DAY = 86_400_000

export const PRESETS = [
  { key: "today", label: "Today", days: 1 },
  { key: "7d", label: "7d", days: 7 },
  { key: "30d", label: "30d", days: 30 },
  { key: "90d", label: "90d", days: 90 },
  { key: "12m", label: "12m", days: 365 },
] as const

// Dates are UTC; `to` is exclusive. Custom ranges come from ?from=&to= with an inclusive `to`.
export type Range = { key: string; from: string; to: string; days: number }
export function rangeOf(params: URLSearchParams, now = new Date()): Range {
  const f = params.get("from"), t = params.get("to")
  if (f && t && /^\d{4}-\d{2}-\d{2}$/.test(f) && /^\d{4}-\d{2}-\d{2}$/.test(t) && f <= t) {
    const to = iso(Date.parse(t) + DAY)
    return { key: "custom", from: f, to, days: Math.round((Date.parse(to) - Date.parse(f)) / DAY) }
  }
  const p = PRESETS.find((p) => p.key === params.get("range")) ?? PRESETS[2]
  const end = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() + 1)
  return { key: p.key, from: iso(end - p.days * DAY), to: iso(end), days: p.days }
}
// The same number of days immediately before.
export const previous = (r: Range): Range => ({ ...r, from: iso(Date.parse(r.from) - r.days * DAY), to: r.from })
export const stampOf = (date: string) => date + "T00:00:00Z"
export const granularityFor = (r: Range) => (r.days <= 2 ? "hour" : r.days <= 120 ? "day" : "week") as Query["granularity"]

// Filters: repeated ?f=dim:op:value
export function filtersOf(params: URLSearchParams): Filter[] {
  return params.getAll("f").flatMap((s) => {
    const m = /^([a-z_]+):([a-z_]+):(.*)$/s.exec(s)
    return m ? [{ dim: m[1], op: m[2], value: m[3] }] : []
  })
}
export const filterParam = (f: Filter) => `${f.dim}:${f.op}:${f.value}`
// API shape: "in" takes an array; numeric dims compare as numbers.
export const apiFilters = (fs: Filter[]) =>
  fs.map((f) => ({ ...f, value: f.op === "in" ? f.value.split(",").map((s) => s.trim()) : f.value }))

// Keeps shared links legible: ":", "," and "/" need no escaping in a query string.
export const readable = (q: string) => q.replace(/%3A/g, ":").replace(/%2C/g, ",").replace(/%2F/g, "/")

// Rewrites the current URL's params; undefined deletes, arrays repeat.
export function setParams(patch: Record<string, string | string[] | undefined>, opts: { page?: string; replace?: boolean } = {}) {
  const q = new URLSearchParams(location.search)
  for (const [k, v] of Object.entries(patch)) {
    q.delete(k)
    if (Array.isArray(v)) v.forEach((x) => q.append(k, x))
    else if (v) q.set(k, v)
  }
  const path = opts.page === undefined ? location.pathname : BASE + opts.page
  const s = q.toString()
  navigate(path + (s ? "?" + readable(s) : ""), opts.replace)
}
export function addFilter(f: Filter) {
  const cur = filtersOf(new URLSearchParams(location.search)).filter((x) => !(x.dim === f.dim && x.op === f.op))
  setParams({ f: [...cur, f].map(filterParam) })
}
export function removeFilter(i: number) {
  const cur = filtersOf(new URLSearchParams(location.search))
  setParams({ f: cur.filter((_, k) => k !== i).map(filterParam) })
}

// Cached fetch keyed by a string. Keeps showing the last data while the next key loads, so panes never flash empty.
// shortcut: the cache keeps the last 60 results in memory; add expiry if the views ever poll.
const cache = new Map<string, unknown>()
export function useData<T>(key: string | null, load: () => Promise<T>) {
  const [s, setS] = useState<{ key: string | null; data?: T; error?: string }>(() => ({ key, data: key ? (cache.get(key) as T | undefined) : undefined }))
  const hit = key !== null && cache.has(key)
  useEffect(() => {
    if (key === null || cache.has(key)) return
    let live = true
    load().then(
      (data) => {
        cache.set(key, data)
        if (cache.size > 60) cache.delete(cache.keys().next().value!)
        if (live) setS({ key, data })
      },
      (e) => live && setS((p) => ({ ...p, key, error: message(e) })),
    )
    return () => {
      live = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key])
  if (hit) return { data: cache.get(key) as T, loading: false, error: "" }
  return { data: s.data, loading: s.key !== key || (!s.data && !s.error), error: s.key === key ? (s.error ?? "") : "" }
}
export const clearCache = () => cache.clear()

export const runQuery = (q: Query) => api<QueryResult>("/api/insights/query", "POST", { ...q, filters: apiFilters(q.filters) })
