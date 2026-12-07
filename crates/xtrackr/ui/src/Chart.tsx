import { useEffect, useRef, useState } from "react"
import type { Day } from "./api"
import { count, dayLabel } from "./report"

const H = 240
const PAD = { top: 16, right: 44, bottom: 24, left: 0 }

// Rounds the axis top up to 1, 2 or 5 times a power of ten (at least 10).
function niceMax(n: number) {
  if (n <= 10) return 10
  const p = 10 ** Math.floor(Math.log10(n))
  return ([1, 2, 5, 10].find((m) => m * p >= n) ?? 10) * p
}

// Tracks an element's width so the SVG draws in real pixels (text stays crisp at any size).
function useWidth() {
  const ref = useRef<HTMLDivElement>(null)
  const [w, setW] = useState(720)
  useEffect(() => {
    const el = ref.current
    if (!el || typeof ResizeObserver === "undefined") return
    const ro = new ResizeObserver(([e]) => setW(Math.max(240, e.contentRect.width)))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  return [ref, w] as const
}

// Pageviews as daily bars with visitors as a line; hovering a day highlights its bar.
export function Chart({ days }: { days: Day[] }) {
  const [ref, W] = useWidth()
  const [hover, setHover] = useState<number | null>(null)
  const max = niceMax(Math.max(0, ...days.map((d) => d.pageviews)))
  const plotW = W - PAD.left - PAD.right
  const plotH = H - PAD.top - PAD.bottom
  const band = plotW / Math.max(1, days.length)
  const barW = Math.max(1, Math.min(28, band * 0.62))
  const cx = (i: number) => PAD.left + band * (i + 0.5)
  const y = (v: number) => PAD.top + plotH - (v / max) * plotH
  const labelEvery = Math.max(1, Math.ceil(days.length / Math.max(2, Math.floor(plotW / 72))))

  function onMove(e: React.PointerEvent<SVGSVGElement>) {
    const box = e.currentTarget.getBoundingClientRect()
    const i = Math.floor((e.clientX - box.left - PAD.left) / band)
    setHover(i >= 0 && i < days.length ? i : null)
  }

  const d = hover === null ? null : days[hover]
  const sum = (k: "pageviews" | "visitors") => days.reduce((s, x) => s + x[k], 0)
  return (
    <figure className="chart" ref={ref}>
      <figcaption className="legend">
        <span className="cap">{d ? dayLabel(d.day) : "Daily"}</span>
        <span>
          <i className="key key-bar" />
          Pageviews <b>{count(d ? d.pageviews : sum("pageviews"))}</b>
        </span>
        <span>
          <i className="key key-line" />
          Visitors <b>{count(d ? d.visitors : sum("visitors"))}</b>
        </span>
      </figcaption>
      <div className="plot">
        <svg
          width={W}
          height={H}
          role="img"
          aria-label="Pageviews and visitors per day"
          onPointerMove={onMove}
          onPointerLeave={() => setHover(null)}
        >
          {[0, max / 2, max].map((t) => (
            <g key={t}>
              <line className="grid" x1={PAD.left} x2={W - PAD.right} y1={y(t)} y2={y(t)} />
              <text className="tick" x={W - PAD.right + 8} y={y(t) + 4}>
                {count(t)}
              </text>
            </g>
          ))}
          {days.map((x, i) => (
            <rect
              key={x.day}
              className={i === hover ? "bar on" : "bar"}
              x={cx(i) - barW / 2}
              y={y(x.pageviews)}
              width={barW}
              height={Math.max(0, PAD.top + plotH - y(x.pageviews))}
            />
          ))}
          <polyline className="vline" points={days.map((x, i) => `${cx(i)},${y(x.visitors)}`).join(" ")} />
          {d && <circle className="vdot" cx={cx(hover!)} cy={y(d.visitors)} r={3.5} />}
          {days.map(
            (x, i) =>
              (days.length - 1 - i) % labelEvery === 0 && (
                <text key={x.day} className="tick" x={cx(i)} y={H - 6} textAnchor="middle">
                  {dayLabel(x.day)}
                </text>
              ),
          )}
        </svg>
        {d && (
          <span className="chip" style={{ left: cx(hover!), top: y(d.pageviews) }}>
            {count(d.pageviews)}
          </span>
        )}
      </div>
    </figure>
  )
}

const weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]

// 7x24 pageviews by UTC weekday and hour; intensity in five steps of the maximum.
export function Heatmap({ hours }: { hours: number[][] }) {
  const [hover, setHover] = useState<[number, number] | null>(null)
  const max = Math.max(0, ...hours.flat())
  const level = (v: number) => (v <= 0 || max === 0 ? 0 : Math.ceil((v / max) * 4))
  return (
    <figure className="heat">
      <figcaption className="legend">
        <span className="cap">Activity by hour</span>
        <span className="muted">
          {hover
            ? `${weekdays[hover[0]]} ${String(hover[1]).padStart(2, "0")}:00 · ${count(hours[hover[0]]?.[hover[1]] ?? 0)} pageviews`
            : "UTC"}
        </span>
      </figcaption>
      <div className="heat-grid" role="img" aria-label="Pageviews by weekday and hour" onPointerLeave={() => setHover(null)}>
        {weekdays.map((w, r) => (
          <div className="heat-row" key={w}>
            <span className="heat-day">{w}</span>
            {Array.from({ length: 24 }, (_, h) => (
              <i key={h} className={`l${level(hours[r]?.[h] ?? 0)}`} onPointerEnter={() => setHover([r, h])} />
            ))}
          </div>
        ))}
        <div className="heat-row heat-hours">
          <span className="heat-day" />
          {Array.from({ length: 24 }, (_, h) => (
            <span key={h}>{h % 6 === 0 ? String(h).padStart(2, "0") : ""}</span>
          ))}
        </div>
      </div>
      <div className="heat-scale muted">
        Less
        {[0, 1, 2, 3, 4].map((l) => (
          <i key={l} className={`l${l}`} />
        ))}
        More
      </div>
    </figure>
  )
}
