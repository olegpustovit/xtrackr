import { Fragment, useEffect, useRef, useState } from "react"
import type { Day } from "./api"
import { count, dayLabel, longDay, short, weekdays } from "./report"

const PAD = { top: 8, right: 4, bottom: 28, left: 48 }

// Axis top and gridline step: four or so intervals of 1, 2, 2.5 or 5 times a power of ten.
function scale(n: number) {
  if (n <= 4) return { max: 4, step: 1 }
  const raw = n / 4
  const p = 10 ** Math.floor(Math.log10(raw))
  const step = Math.max(1, ([1, 2, 2.5, 5, 10].find((m) => m * p >= raw) ?? 10) * p)
  return { max: Math.ceil(n / step) * step, step }
}

// Monotone cubic path through the points (no overshoot past the data).
function curve(p: [number, number][]) {
  const n = p.length
  const dx = p.slice(1).map((q, i) => q[0] - p[i][0])
  const s = p.slice(1).map((q, i) => (q[1] - p[i][1]) / (dx[i] || 1))
  const m = p.map((_, i) =>
    i === 0 ? s[0] : i === n - 1 ? s[n - 2] : s[i - 1] * s[i] <= 0 ? 0 : (3 * (dx[i - 1] + dx[i])) / ((2 * dx[i] + dx[i - 1]) / s[i - 1] + (dx[i] + 2 * dx[i - 1]) / s[i]),
  )
  const f = (v: number) => v.toFixed(1)
  let d = `M${f(p[0][0])},${f(p[0][1])}`
  for (let i = 0; i < n - 1; i++) {
    const h = dx[i] / 3
    d += `C${f(p[i][0] + h)},${f(p[i][1] + m[i] * h)} ${f(p[i + 1][0] - h)},${f(p[i + 1][1] - m[i + 1] * h)} ${f(p[i + 1][0])},${f(p[i + 1][1])}`
  }
  return d
}

// Tracks an element's width so the SVG draws in real pixels (text stays crisp at any size).
function useWidth() {
  const ref = useRef<HTMLDivElement>(null)
  const [w, setW] = useState(960)
  useEffect(() => {
    const el = ref.current
    if (!el || typeof ResizeObserver === "undefined") return
    const ro = new ResizeObserver(([e]) => setW(Math.max(240, e.contentRect.width)))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  return [ref, w] as const
}

// Visitors as the accent area, pageviews as a quieter neutral line. Pointer or arrow keys pick a day.
export function Chart({ days }: { days: Day[] }) {
  const [ref, W] = useWidth()
  const [hover, setHover] = useState<number | null>(null)
  const H = W < 560 ? 200 : 260
  const n = days.length
  const { max, step } = scale(Math.max(0, ...days.map((d) => d.pageviews)))
  const plotW = W - PAD.left - PAD.right
  const base = H - PAD.bottom
  const x = (i: number) => PAD.left + (n > 1 ? (i / (n - 1)) * plotW : plotW / 2)
  const y = (v: number) => base - (v / max) * (base - PAD.top)
  const line = (k: "pageviews" | "visitors") => curve(days.map((d, i) => [x(i), y(d[k])]))
  const every = Math.max(1, Math.ceil(n / Math.max(2, Math.floor(plotW / 84))))
  const ticks = Array.from({ length: max / step + 1 }, (_, i) => i * step)

  function onPointer(e: React.PointerEvent<SVGSVGElement>) {
    const box = e.currentTarget.getBoundingClientRect()
    const i = n > 1 ? Math.round(((e.clientX - box.left - PAD.left) / plotW) * (n - 1)) : 0
    setHover(Math.min(n - 1, Math.max(0, i)))
  }
  function onKey(e: React.KeyboardEvent) {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return
    e.preventDefault()
    const dir = e.key === "ArrowLeft" ? -1 : 1
    setHover((h) => Math.min(n - 1, Math.max(0, (h ?? (dir > 0 ? -1 : n)) + dir)))
  }

  const d = hover === null ? null : days[hover]
  const dots = hover !== null ? [hover] : n === 1 ? [0] : []
  return (
    <figure className="chart">
      <figcaption className="block-head">
        <h2 className="block-title">Visitors and pageviews</h2>
        <ul className="legend">
          <li>
            <i className="sw sw-v" />
            Visitors
          </li>
          <li>
            <i className="sw sw-p" />
            Pageviews
          </li>
        </ul>
      </figcaption>
      <div className="plot" ref={ref}>
        <svg
          width={W}
          height={H}
          role="img"
          aria-label="Visitors and pageviews per day. Use the arrow keys to read each day."
          tabIndex={0}
          onKeyDown={onKey}
          onBlur={() => setHover(null)}
          onPointerMove={onPointer}
          onPointerDown={onPointer}
          onPointerLeave={() => setHover(null)}
        >
          {ticks.map((t) => (
            <g key={t}>
              <line className="gl" x1={PAD.left} x2={W - PAD.right} y1={Math.round(y(t)) + 0.5} y2={Math.round(y(t)) + 0.5} />
              <text className="tick" x={PAD.left - 10} y={y(t)} dy="0.32em" textAnchor="end">
                {short(t)}
              </text>
            </g>
          ))}
          {days.map(
            (day, i) =>
              (n - 1 - i) % every === 0 && (
                <text key={day.day} className="tick" x={x(i)} y={H - 6} textAnchor={n === 1 ? "middle" : i === 0 ? "start" : i === n - 1 ? "end" : "middle"}>
                  {dayLabel(day.day)}
                </text>
              ),
          )}
          {hover !== null && <line className="cross" x1={x(hover)} x2={x(hover)} y1={PAD.top} y2={base} />}
          {n > 1 && (
            <>
              <path className="area" d={`${line("visitors")}L${x(n - 1)},${base}L${x(0)},${base}Z`} />
              <path className="pv" d={line("pageviews")} />
              <path className="vis" d={line("visitors")} />
            </>
          )}
          {dots.map((i) => (
            <Fragment key={i}>
              <circle className="dot dot-p" cx={x(i)} cy={y(days[i].pageviews)} r={3.5} />
              <circle className="dot dot-v" cx={x(i)} cy={y(days[i].visitors)} r={4} />
            </Fragment>
          ))}
        </svg>
        {d && hover !== null && (
          <div className="tip" style={{ left: x(hover) }} data-side={x(hover) > W / 2 ? "left" : "right"} role="status">
            <div className="tip-date">{longDay(d.day)}</div>
            <div className="tip-row">
              <i className="sw sw-v" />
              Visitors <b>{count(d.visitors)}</b>
            </div>
            <div className="tip-row">
              <i className="sw sw-p" />
              Pageviews <b>{count(d.pageviews)}</b>
            </div>
          </div>
        )}
      </div>
    </figure>
  )
}

const hh = (h: number) => String(h).padStart(2, "0")

// 7x24 pageviews by UTC weekday and hour; a single-hue ramp in five steps of the maximum.
export function Heatmap({ hours }: { hours: number[][] }) {
  const [hover, setHover] = useState<[number, number] | null>(null)
  const max = Math.max(0, ...hours.flat())
  const level = (v: number) => (v <= 0 || max === 0 ? 0 : Math.ceil((v / max) * 4))
  const at = (r: number, h: number) => hours[r]?.[h] ?? 0
  return (
    <figure className="heat">
      <figcaption className="block-head">
        <h2 className="block-title">Activity by hour</h2>
        <p className="block-note">
          {hover
            ? `${weekdays[hover[0]]} ${hh(hover[1])}:00–${hh(hover[1] + 1)}:00 UTC · ${count(at(...hover))} pageviews`
            : "Pageviews by weekday and hour, UTC"}
        </p>
      </figcaption>
      <div className="heat-grid" role="img" aria-label="Pageviews by weekday and hour, UTC" onPointerLeave={() => setHover(null)}>
        {weekdays.map((w, r) => (
          <Fragment key={w}>
            <span className="heat-axis">{w}</span>
            {Array.from({ length: 24 }, (_, h) => (
              <i key={h} className={`l${level(at(r, h))}`} onPointerEnter={() => setHover([r, h])} />
            ))}
          </Fragment>
        ))}
        <span />
        {Array.from({ length: 24 }, (_, h) => (
          <span key={h} className="heat-axis">
            {h % 6 === 0 ? hh(h) : ""}
          </span>
        ))}
      </div>
      <div className="heat-legend" aria-hidden="true">
        <span>Less</span>
        {[0, 1, 2, 3, 4].map((l) => (
          <i key={l} className={`l${l}`} />
        ))}
        <span>More</span>
      </div>
    </figure>
  )
}
