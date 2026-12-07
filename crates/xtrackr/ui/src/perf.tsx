// Scroll benchmark for DataGrid: 100k rows x 12 columns. window.runPerf(kind) scrolls one step per frame
// and reports frame intervals plus the time each scroll-driven render took (performance measures "grid-scroll").
import { createRoot } from "react-dom/client"
import { DataGrid, gridPerf, type GridColumn } from "./DataGrid"
import "./app.css"

const N = 100_000
const pages = ["/", "/pricing", "/docs/install", "/blog/first-party-analytics", "/docs/api", "/changelog"]
const rows = Array.from({ length: N }, (_, i) => [
  `${pages[i % pages.length]}?ref=${i}`, ["US", "DE", "GB", "FR", "NL"][i % 5], ["desktop", "mobile", "tablet"][i % 3],
  (i * 7919) % 10007, (i * 104729) % 50021, (i * 31) % 997, ((i * 13) % 100) / 100, (i * 17) % 600, (i % 9) + 1,
  (i * 3) % 41, (i * 4250) % 99991, ["Chrome", "Safari", "Firefox"][i % 3],
])
const columns: GridColumn[] = [
  { key: "page", label: "Page", width: 260 }, { key: "country", label: "Country", type: "country" }, { key: "device", label: "Device" },
  { key: "visitors", label: "Visitors", type: "int", bar: true }, { key: "pageviews", label: "Pageviews", type: "int" },
  { key: "sessions", label: "Sessions", type: "int" }, { key: "bounce", label: "Bounce rate", type: "percent" },
  { key: "dur", label: "Avg. session", type: "duration" }, { key: "pps", label: "Pages / session", type: "float" },
  { key: "conv", label: "Conversions", type: "int" }, { key: "rev", label: "Revenue", type: "money" }, { key: "browser", label: "Browser" },
]

createRoot(document.getElementById("root")!).render(
  <div style={{ height: "100vh" }}>
    <DataGrid label="Perf" columns={columns} rows={rows} />
  </div>,
)

const pct = (a: number[], p: number) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))] ?? 0
const r1 = (x: number) => Math.round(x * 100) / 100
// kind: "slow" (4 rows per frame), "fast" (2,000 px per frame), "horizontal"
;(window as unknown as { runPerf: (kind: string, frames?: number) => Promise<unknown> }).runPerf = (kind, frames = 600) =>
  new Promise((done) => {
    const el = document.querySelector<HTMLElement>(".dg-scroll")!
    el.scrollTop = 0
    el.scrollLeft = 0
    performance.clearMeasures()
    gridPerf.on = true
    const gaps: number[] = []
    let last = 0, k = 0
    const step = (t: number) => {
      if (last) gaps.push(t - last)
      last = t
      if (kind === "horizontal") el.scrollLeft = (k * 40) % (el.scrollWidth - el.clientWidth)
      else el.scrollTop += kind === "fast" ? 2000 : 96
      if (++k < frames) requestAnimationFrame(step)
      else {
        gridPerf.on = false
        const renders = performance.getEntriesByName("grid-scroll").map((m) => m.duration)
        done({
          kind,
          frames: gaps.length,
          frameAvg: r1(gaps.reduce((s, x) => s + x, 0) / gaps.length),
          frameP95: r1(pct(gaps, 0.95)),
          frameMax: r1(Math.max(...gaps)),
          over17ms: gaps.filter((g) => g > 17.5).length,
          renders: renders.length,
          renderAvg: r1(renders.reduce((s, x) => s + x, 0) / Math.max(1, renders.length)),
          renderP95: r1(pct(renders, 0.95)),
          renderMax: r1(Math.max(0, ...renders)),
          domCells: document.querySelectorAll(".dg-c").length,
        })
      }
    }
    requestAnimationFrame(step)
  })
