// Events: the raw event stream, newest first, fetched 200 at a time with keyset pagination (?before=<last id>)
// as the grid scrolls near its end. A row click opens every field of that event on the right.
import { useEffect, useRef, useState } from "react"
import { api, message, type Filter } from "./api"
import type { View } from "./App"
import { DataGrid, type GridColumn, type GridRow } from "./DataGrid"
import { cellText, count } from "./fmt"
import { Split } from "./Split"
import { filterParam, filtersOf, stampOf, type Range } from "./state"
import { GeoCredit, NoSite, Pane } from "./ui"

export const PAGE = 200
type Page = { columns: { name: string }[]; rows: unknown[][]; next: string | null }

// API column -> grid column. "region" is shown when the server sends it.
const COLS: [string, GridColumn][] = [
  ["ts", { key: "ts", label: "Time (UTC)", type: "time" }],
  ["name", { key: "name", label: "Event", width: 116 }],
  ["path", { key: "path", label: "Page", width: 200 }],
  ["referrer", { key: "referrer", label: "Referrer", width: 150 }],
  ["country", { key: "country", label: "Country", type: "country", width: 140 }],
  ["region", { key: "region", label: "Region", width: 130 }],
  ["city", { key: "city", label: "City", width: 112 }],
  ["os", { key: "os", label: "OS", width: 80 }],
  ["device", { key: "device", label: "Device", width: 72 }],
  ["browser", { key: "browser", label: "Browser", width: 100 }],
  ["screen_w", { key: "screen_w", label: "Screen", type: "int", width: 68 }],
  ["language", { key: "language", label: "Language", width: 76 }],
  ["ip", { key: "ip", label: "IP", width: 112 }],
  ["browser_id", { key: "browser_id", label: "Visitor", width: 84 }],
]
const COLUMNS = COLS.map(([, c]) => c)
const FIELDS: Record<string, string> = {
  id: "Event ID", ts: "Time (UTC)", name: "Event", path: "Page", referrer: "Referrer", browser_id: "Visitor ID", session_id: "Session ID",
  customer_id: "Customer ID", ip: "IP address", country: "Country", region: "Region", city: "City", os: "OS", device: "Device",
  browser: "Browser", screen_w: "Screen width", language: "Language",
}
const GEO = new Set(["country", "region", "city"])

export function eventsUrl(site: string, range: Range, filters: Filter[], before: string | null) {
  const q = new URLSearchParams({ site, from: stampOf(range.from), to: stampOf(range.to), limit: String(PAGE) })
  if (before) q.set("before", before)
  filters.forEach((f) => q.append("f", filterParam(f)))
  return "/api/insights/events?" + q
}

type State = { key: string; names: string[]; raw: unknown[][]; rows: GridRow[]; next: string | null; done: boolean; busy: boolean; error: string }
const fresh = (key: string): State => ({ key, names: [], raw: [], rows: [], next: null, done: false, busy: true, error: "" })
function append(p: State, page: Page): State {
  const names = page.columns.map((c) => c.name)
  const idx = COLS.map(([n]) => names.indexOf(n))
  // Grid rows in COLS order; the extra last cell points back at the raw row for the detail pane.
  const rows = page.rows.map((r, j) => [
    ...COLS.map(([n], k) => {
      const v = idx[k] < 0 ? null : r[idx[k]]
      return n === "ip" ? (v ?? "—") : n === "browser_id" && v ? String(v).slice(0, 8) : v
    }),
    p.raw.length + j,
  ])
  return { ...p, names, raw: [...p.raw, ...page.rows], rows: [...p.rows, ...rows], next: page.next, done: !page.next, busy: false }
}

export function Events({ site, range, params }: View) {
  const filters = filtersOf(params)
  const key = JSON.stringify([site, range.from, range.to, filters])
  const [s, setS] = useState<State>(() => fresh(key))
  const [open, setOpen] = useState<number | null>(null)
  const inflight = useRef("")
  const st = s.key === key ? s : fresh(key)

  const gen = useRef(0)
  const load = (before: string | null) => {
    const url = eventsUrl(site!, range, filters, before)
    if (inflight.current === url) return
    inflight.current = url
    const g = gen.current
    const done = (fn: (p: State) => State) => {
      if (g !== gen.current) return
      inflight.current = ""
      setS((p) => (p.key === key ? fn(p) : p))
    }
    setS((p) => ({ ...(p.key === key ? p : fresh(key)), busy: true, error: "" }))
    api<Page>(url).then(
      // A page arriving twice (or late) is dropped: it must continue from the current end.
      (page) => done((p) => (p.raw.length && p.next !== before ? p : append(p, page))),
      (e) => done((p) => ({ ...p, busy: false, error: message(e) })),
    )
  }
  useEffect(() => {
    if (!site) return
    gen.current++
    inflight.current = ""
    setS(fresh(key))
    setOpen(null)
    load(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key])
  const more = () => st.next && !st.busy && !st.error && load(st.next)

  if (!site) return <NoSite />
  const status = (
    <span className="status">
      <span>
        {count(st.rows.length)} events{st.done ? "" : " so far"}
      </span>
      {st.busy && <span>Loading…</span>}
      {st.error && (
        <>
          <span className="error">{st.error}</span>
          <button type="button" className="ghost" onClick={() => load(st.next)}>
            Retry
          </button>
        </>
      )}
      {!st.busy && !st.error && !st.done && st.rows.length > 0 && (
        <button type="button" className="ghost" onClick={more}>
          Load more
        </button>
      )}
    </span>
  )
  const raw = open !== null ? st.raw[open] : null
  return (
    <div className={"events" + (st.busy && !st.rows.length ? " loading" : "")}>
      <Split id="events" initial={0.72} min={320}>
        <Pane title="Events, newest first" actions={status} className="result">
          <DataGrid
            label="Events"
            columns={COLUMNS}
            rows={st.rows}
            onRowClick={(r) => setOpen(Number(r[r.length - 1]))}
            onEnd={more}
            empty={st.busy ? "" : "No events match in this range."}
          />
        </Pane>
        {raw && (
          <Pane
            title="Event"
            actions={
              <button type="button" className="ghost icon" aria-label="Close event" onClick={() => setOpen(null)}>
                ×
              </button>
            }
          >
            <dl className="kv">
              {st.names.map((n, i) => {
                const v = raw[i]
                const text = v == null || v === "" ? "—" : n === "country" ? cellText("country", v) : n === "ts" ? cellText("time", v) : String(v)
                return (
                  <div key={n} className={GEO.has(n) ? "geo" : undefined}>
                    <dt>{FIELDS[n] ?? n}</dt>
                    <dd className={n === "ts" || n.endsWith("_id") || n === "id" || n === "ip" || n === "screen_w" ? "mono" : undefined}>{text}</dd>
                  </div>
                )
              })}
            </dl>
            <GeoCredit />
          </Pane>
        )}
      </Split>
    </div>
  )
}
