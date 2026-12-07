import { useState } from "react"
import type { Day } from "./api"
import { count } from "./report"

const series = [
  { key: "pageviews", label: "Pageviews" },
  { key: "visitors", label: "Visitors" },
  { key: "sessions", label: "Sessions" },
] as const

const W = 720
const H = 220
const PAD = { top: 12, right: 12, bottom: 24, left: 44 }

// Rounds the axis top up to 1, 2 or 5 times a power of ten.
function niceMax(n: number) {
  if (n <= 0) return 1
  const p = 10 ** Math.floor(Math.log10(n))
  return ([1, 2, 5, 10].find((m) => m * p >= n) ?? 10) * p
}

export function Chart({ days }: { days: Day[] }) {
  const [hover, setHover] = useState<number | null>(null)
  const max = niceMax(Math.max(0, ...days.flatMap((d) => series.map((s) => d[s.key]))))
  const plotW = W - PAD.left - PAD.right
  const plotH = H - PAD.top - PAD.bottom
  const x = (i: number) => PAD.left + (days.length > 1 ? (i / (days.length - 1)) * plotW : plotW / 2)
  const y = (v: number) => PAD.top + plotH - (v / max) * plotH
  const ticks = [0, max / 2, max]

  function onMove(e: React.PointerEvent<SVGSVGElement>) {
    const box = e.currentTarget.getBoundingClientRect()
    const px = ((e.clientX - box.left) / box.width) * W
    const i = Math.round(((px - PAD.left) / plotW) * (days.length - 1))
    setHover(Math.min(days.length - 1, Math.max(0, i)))
  }

  const d = hover === null ? null : days[hover]
  return (
    <figure className="chart">
      <figcaption>
        <ul className="legend">
          {series.map((s, i) => (
            <li key={s.key}>
              <span className={`key s${i + 1}`} />
              {s.label}
              {d && <strong>{count(d[s.key])}</strong>}
            </li>
          ))}
          <li className="muted">{d ? d.day : `${days[0]?.day ?? ""} to ${days.at(-1)?.day ?? ""}`}</li>
        </ul>
      </figcaption>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label="Pageviews, visitors and sessions per day"
        onPointerMove={onMove}
        onPointerLeave={() => setHover(null)}
      >
        {ticks.map((t) => (
          <g key={t}>
            <line className="grid" x1={PAD.left} x2={W - PAD.right} y1={y(t)} y2={y(t)} />
            <text className="tick" x={PAD.left - 6} y={y(t) + 4} textAnchor="end">
              {count(t)}
            </text>
          </g>
        ))}
        {days.length > 0 && (
          <>
            <text className="tick" x={PAD.left} y={H - 6}>
              {days[0].day}
            </text>
            <text className="tick" x={W - PAD.right} y={H - 6} textAnchor="end">
              {days.at(-1)!.day}
            </text>
          </>
        )}
        {hover !== null && <line className="cross" x1={x(hover)} x2={x(hover)} y1={PAD.top} y2={PAD.top + plotH} />}
        {series.map((s, i) => (
          <polyline
            key={s.key}
            className={`line s${i + 1}`}
            points={days.map((d, j) => `${x(j)},${y(d[s.key])}`).join(" ")}
          />
        ))}
        {d &&
          series.map((s, i) => <circle key={s.key} className={`dot s${i + 1}`} cx={x(hover!)} cy={y(d[s.key])} r={4} />)}
      </svg>
    </figure>
  )
}
