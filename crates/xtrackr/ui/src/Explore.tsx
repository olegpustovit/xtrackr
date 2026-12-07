// Explore: a query builder over /api/insights/query. The last run query lives in the URL
// (?m=metrics&d=dimensions&g=granularity&s=-sort&n=limit, filters in the global ?f=), so every result is a shareable link.
import { useLayoutEffect, useRef, useState } from "react"
import { api, message, type Meta, type Query, type QueryResult } from "./api"
import type { View } from "./App"
import { BarChart, TimeChart } from "./Chart"
import { DataGrid, type GridColumn } from "./DataGrid"
import { FilterRows } from "./Filters"
import { DIM_LABELS, METRIC_LABELS, cellText, colType, day, label, longDay, metricText, short, stamp } from "./fmt"
import { Split } from "./Split"
import { addFilter, apiFilters, filtersOf, runQuery, setParams, stampOf, useData } from "./state"
import { Pane, Seg } from "./ui"

type Gran = "" | "hour" | "day" | "week" | "month"
type Draft = { metrics: string[]; dims: string[]; g: Gran; sort: string; desc: boolean; limit: number }
const GRANS: [Gran, string][] = [["", "None"], ["hour", "Hour"], ["day", "Day"], ["week", "Week"], ["month", "Month"]]
const LIMITS = [100, 1000, 10000]

const list = (s: string | null) => (s ? s.split(",").filter(Boolean) : [])
export function draftOf(p: URLSearchParams): Draft {
  const metrics = list(p.get("m")).filter((m) => m in METRIC_LABELS)
  const dims = list(p.get("d")).filter((d) => d in DIM_LABELS && d !== "time").slice(0, 3)
  const s = p.get("s") ?? ""
  const g = (GRANS.find(([v]) => v === p.get("g"))?.[0] ?? "") as Gran
  const limit = Number(p.get("n"))
  return {
    metrics: metrics.length ? metrics : ["visitors", "pageviews"],
    dims: p.has("d") ? dims : ["page"],
    g,
    sort: s.replace(/^-/, ""),
    desc: !s || s.startsWith("-"),
    limit: LIMITS.includes(limit) ? limit : 1000,
  }
}
const paramsOf = (d: Draft) => ({
  m: d.metrics.join(","),
  d: d.dims.join(","),
  g: d.g || undefined,
  s: d.sort ? (d.desc ? "-" : "") + d.sort : undefined,
  n: d.limit === 1000 ? undefined : String(d.limit),
})

export function Explore({ site, range, params }: View) {
  const run = draftOf(params)
  const runKey = JSON.stringify(run)
  const filters = filtersOf(params)
  const [draft, setDraft] = useState<{ base: string; d: Draft }>({ base: runKey, d: run })
  // The URL changed from outside (palette, back button): start over from it.
  const d = draft.base === runKey ? draft.d : run
  if (draft.base !== runKey) setDraft({ base: runKey, d: run })
  const edit = (patch: Partial<Draft>) => setDraft({ base: runKey, d: { ...d, ...patch } })
  const dirty = JSON.stringify(d) !== runKey

  const meta = useData<Meta>("meta", () => api<Meta>("/api/insights/meta"))
  const dimNames = meta.data?.dimensions.map((x) => x.name) ?? Object.keys(DIM_LABELS).filter((k) => k !== "time")
  const metricNames = meta.data?.metrics.map((x) => x.name) ?? Object.keys(METRIC_LABELS)

  const query: Query | null = site
    ? {
        site,
        from: stampOf(range.from),
        to: stampOf(range.to),
        metrics: run.metrics,
        dimensions: run.dims,
        filters,
        granularity: run.g || null,
        sort: run.sort ? { by: run.sort, desc: run.desc } : null,
        limit: run.limit,
      }
    : null
  const res = useData<QueryResult & { at: number }>(query && JSON.stringify(["q", query]), () =>
    runQuery(query!).then((r) => ({ ...r, at: performance.now() })),
  )
  const result = res.data

  // Time from response to painted grid, written straight to the status line.
  const timing = useRef<HTMLSpanElement>(null)
  const timed = useRef(new WeakSet<object>())
  useLayoutEffect(() => {
    if (!result || timed.current.has(result) || !timing.current) return
    timed.current.add(result)
    timing.current.textContent = `render ${Math.round(performance.now() - result.at)} ms`
  }, [result])

  const submit = (e?: React.FormEvent) => {
    e?.preventDefault()
    setParams(paramsOf(d))
  }
  const [csvError, setCsvError] = useState("")
  const exportCsv = async () => {
    if (!query) return
    setCsvError("")
    try {
      const r = await fetch("/api/insights/query.csv", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ ...query, filters: apiFilters(query.filters), limit: 100_000 }),
      })
      if (!r.ok) throw new Error(`Export failed (${r.status})`)
      const a = document.createElement("a")
      a.href = URL.createObjectURL(await r.blob())
      a.download = `${site}-${range.from}-${range.to}.csv`
      a.click()
      setTimeout(() => URL.revokeObjectURL(a.href), 1000)
    } catch (e) {
      setCsvError(message(e))
    }
  }

  const showChart = params.get("c") !== "0"
  const columns: GridColumn[] =
    result?.columns.map((c, i) => ({
      key: c.name,
      label: label(c.name),
      type: colType(c.name, c.type),
      bar: c.kind === "metric" && i === result.columns.findIndex((x) => x.kind === "metric"),
    })) ?? []
  const firstDim = result?.columns.findIndex((c) => c.kind === "dimension" && c.name !== "time") ?? -1
  const onRow = (row: readonly unknown[], key: string) => {
    if (!result) return
    let i = result.columns.findIndex((c) => c.name === key)
    if (i < 0 || result.columns[i].kind !== "dimension" || key === "time") i = firstDim
    if (i < 0) return
    addFilter({ dim: result.columns[i].name, op: "eq", value: String(row[i]) })
  }

  const builder = (
    <Pane title="Query" className="builder">
      <form onSubmit={submit} onKeyDown={(e) => e.key === "Enter" && !(e.target instanceof HTMLButtonElement) && submit(e)}>
        <fieldset>
          <legend>Metrics</legend>
          <div className="checks">
            {metricNames.map((m) => (
              <label key={m} className="check">
                <input
                  type="checkbox"
                  checked={d.metrics.includes(m)}
                  onChange={(e) => edit({ metrics: e.target.checked ? metricNames.filter((x) => x === m || d.metrics.includes(x)) : d.metrics.filter((x) => x !== m) })}
                />
                {label(m)}
              </label>
            ))}
          </div>
        </fieldset>
        <fieldset>
          <legend>Dimensions</legend>
          {[0, 1, 2].map((i) => (
            <select
              key={i}
              aria-label={`Dimension ${i + 1}`}
              value={d.dims[i] ?? ""}
              disabled={i > d.dims.length}
              onChange={(e) => {
                const dims = [...d.dims]
                if (e.target.value) dims[i] = e.target.value
                else dims.splice(i)
                edit({ dims })
              }}
            >
              <option value="">{i === 0 ? "None (totals)" : "None"}</option>
              {dimNames
                .filter((x) => x === d.dims[i] || !d.dims.includes(x))
                .map((x) => (
                  <option key={x} value={x}>
                    {label(x)}
                  </option>
                ))}
            </select>
          ))}
        </fieldset>
        <fieldset>
          <legend>Time</legend>
          <Seg label="Granularity" value={d.g} options={GRANS} onChange={(g) => edit({ g })} />
        </fieldset>
        <fieldset>
          <legend>Filters</legend>
          <FilterRows filters={filters} dims={dimNames} />
        </fieldset>
        <fieldset className="inline">
          <legend>Sort</legend>
          <select aria-label="Sort by" value={d.sort} onChange={(e) => edit({ sort: e.target.value })}>
            <option value="">Default</option>
            {[...(d.g ? ["time"] : []), ...d.dims, ...d.metrics].map((x) => (
              <option key={x} value={x}>
                {label(x)}
              </option>
            ))}
          </select>
          <Seg label="Direction" value={d.desc ? "desc" : "asc"} options={[["desc", "Desc"], ["asc", "Asc"]] as const} onChange={(v) => edit({ desc: v === "desc" })} />
          <select aria-label="Row limit" value={d.limit} onChange={(e) => edit({ limit: Number(e.target.value) })}>
            {LIMITS.map((n) => (
              <option key={n} value={n}>
                {n.toLocaleString("en-US")} rows
              </option>
            ))}
          </select>
        </fieldset>
        <div className="run">
          <button type="submit" className="primary" disabled={!d.metrics.length}>
            Run <kbd>Enter</kbd>
          </button>
          {dirty && <span className="muted">Changes not run yet</span>}
        </div>
      </form>
    </Pane>
  )

  const chart = result && showChart ? <ResultChart result={result} /> : null
  const status = (
    <span className="status">
      {result && (
        <>
          <span>{result.total_rows.toLocaleString("en-US")} rows{result.total_rows > result.rows.length ? ` (showing ${result.rows.length.toLocaleString("en-US")})` : ""}</span>
          <span>server {result.elapsed_ms} ms</span>
          <span ref={timing} />
        </>
      )}
      {res.loading && <span>Running…</span>}
      {(res.error || csvError) && <span className="error">{res.error || csvError}</span>}
      <button type="button" className="ghost" aria-pressed={showChart} onClick={() => setParams({ c: showChart ? "0" : undefined }, { replace: true })}>
        Chart
      </button>
      <button type="button" className="ghost" onClick={exportCsv} disabled={!result}>
        Export CSV
      </button>
    </span>
  )
  const grid = (
    <Pane title="Result" actions={status} className="result">
      {result ? (
        <DataGrid
          label="Query result"
          columns={columns}
          rows={result.rows}
          totals={result.totals}
          sort={run.sort ? { key: run.sort, desc: run.desc } : null}
          onSort={(s) => setParams({ s: (s.desc ? "-" : "") + s.key })}
          onRowClick={onRow}
          activate="dblclick"
          empty="No rows match. Loosen the filters or widen the date range."
        />
      ) : (
        <p className="muted pad">{site ? (res.error ? "" : "Running…") : "Pick a site first."}</p>
      )}
    </Pane>
  )

  return (
    <div className={"explore" + (res.loading ? " loading" : "")}>
      <Split id="explore" initial={0.2} min={260}>
        {builder}
        {chart ? (
          <Split id="explore-chart" dir="column" initial={0.34} min={120}>
            <Pane title={`${label(run.metrics[0])}${run.g || run.dims.length ? " by " + [run.g && "time", ...run.dims.map(label)].filter(Boolean).join(", ").toLowerCase() : ""}`}>{chart}</Pane>
            {grid}
          </Split>
        ) : (
          grid
        )}
      </Split>
    </div>
  )
}

// First metric over time when time is the only dimension; otherwise bars for the first 30 rows in grid order.
function ResultChart({ result }: { result: QueryResult }) {
  const mi = result.columns.findIndex((c) => c.kind === "metric")
  const m = result.columns[mi]?.name
  const dims = result.columns.filter((c) => c.kind === "dimension")
  if (!m || dims.length === 0) return <p className="muted pad">Add a dimension or a granularity to chart.</p>
  const fmt = (v: number) => metricText(m, v)
  if (dims.length === 1 && dims[0].name === "time") {
    const points = [...result.rows].sort((a, b) => (String(a[0]) < String(b[0]) ? -1 : 1)).map((r) => ({ t: String(r[0]), v: Number(r[mi]) || 0 }))
    const hourly = points.length > 1 && !points[1].t.endsWith("T00:00:00Z")
    return (
      <TimeChart
        points={points}
        name={label(m)}
        label={`${label(m)} over time`}
        format={fmt}
        axis={(v) => (m === "bounce_rate" ? Math.round(v * 100) + "%" : m === "revenue_cents" ? short(v / 100) : short(v))}
        tickLabel={(t) => (hourly ? t.slice(11, 16) : day(t))}
        tipLabel={(t) => (hourly ? stamp(t).slice(0, 16) : longDay(t))}
      />
    )
  }
  const items = result.rows.slice(0, 30).map((r) => ({
    key: dims.map((dc) => cellText(colType(dc.name, dc.type), r[result.columns.indexOf(dc)])).join(" · "),
    v: Number(r[mi]) || 0,
  }))
  return <BarChart items={items} label={`${label(m)} by row`} format={fmt} />
}
