// SVG charts sized in device pixels from their container: a time series with a previous-period overlay,
// a sparkline, and horizontal bars. One accent series; the comparison is gray and dashed.
import { useLayoutEffect, useRef, useState } from "react"

export function useSize<T extends HTMLElement>() {
  const ref = useRef<T>(null)
  const [size, setSize] = useState({ w: 0, h: 0 })
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const ro = new ResizeObserver(([e]) => setSize({ w: Math.round(e.contentRect.width), h: Math.round(e.contentRect.height) }))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  return [ref, size] as const
}

// 0, then 1/2/2.5/5 x 10^n steps so the top tick covers the max.
export function ticks(max: number, count = 5) {
  if (max <= 0) return [0, 1]
  const raw = max / count
  const mag = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw
  const out = []
  for (let v = 0; v < max + step * 0.999; v += step) out.push(Math.round(v * 1000) / 1000)
  return out
}

export type SeriesPoint = { t: string; v: number }

export function TimeChart({
  points,
  compare,
  label,
  name,
  format,
  axis,
  tickLabel,
  tipLabel,
}: {
  points: SeriesPoint[]
  compare?: number[]
  label: string
  name: string
  format: (v: number) => string
  axis: (v: number) => string
  tickLabel: (t: string) => string
  tipLabel: (t: string) => string
}) {
  const [ref, { w, h }] = useSize<HTMLDivElement>()
  const [hover, setHover] = useState<number | null>(null)
  const pad = { l: 48, r: 12, t: 8, b: 20 }
  const iw = Math.max(0, w - pad.l - pad.r), ih = Math.max(0, h - pad.t - pad.b)
  const max = Math.max(1, ...points.map((p) => p.v), ...(compare ?? []))
  const ys = ticks(max)
  const top = ys[ys.length - 1]
  const n = points.length
  const x = (i: number) => pad.l + (n <= 1 ? iw / 2 : (i / (n - 1)) * iw)
  const y = (v: number) => pad.t + ih - (v / top) * ih
  const line = (vs: number[]) => vs.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join("")
  const main = line(points.map((p) => p.v))
  const every = Math.max(1, Math.ceil(n / Math.max(1, Math.floor(iw / 72))))
  const move = (e: React.PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect()
    const i = Math.round(((e.clientX - r.left - pad.l) / Math.max(1, iw)) * (n - 1))
    setHover(n ? Math.max(0, Math.min(n - 1, i)) : null)
  }
  const tipLeft = hover !== null && x(hover) > w / 2
  return (
    <div className="chart" ref={ref} role="img" aria-label={label} onPointerMove={move} onPointerLeave={() => setHover(null)}>
      {w > 0 && h > 0 && (
        <svg width={w} height={h} aria-hidden="true">
          {ys.map((v) => (
            <g key={v}>
              <line className="grid" x1={pad.l} x2={w - pad.r} y1={Math.round(y(v)) + 0.5} y2={Math.round(y(v)) + 0.5} />
              <text className="tick" x={pad.l - 6} y={y(v) + 3.5} textAnchor="end">
                {axis(v)}
              </text>
            </g>
          ))}
          {points.map((p, i) =>
            i % every === 0 ? (
              <text key={p.t} className="tick" x={x(i)} y={h - 5} textAnchor={i === 0 ? "start" : "middle"}>
                {tickLabel(p.t)}
              </text>
            ) : null,
          )}
          {compare && compare.length > 1 && <path className="cmp" d={line(compare.slice(0, n))} />}
          {n > 0 && <path className="area" d={`${main}L${x(n - 1)},${y(0)}L${x(0)},${y(0)}Z`} />}
          <path className="line" d={main} />
          {hover !== null && (
            <g>
              <line className="cross" x1={Math.round(x(hover)) + 0.5} x2={Math.round(x(hover)) + 0.5} y1={pad.t} y2={pad.t + ih} />
              <circle className="dot" cx={x(hover)} cy={y(points[hover].v)} r={3.5} />
            </g>
          )}
        </svg>
      )}
      {hover !== null && points[hover] && (
        <div className="tip" style={{ left: tipLeft ? undefined : x(hover) + 12, right: tipLeft ? w - x(hover) + 12 : undefined }}>
          <div className="tip-t">{tipLabel(points[hover].t)}</div>
          <div className="tip-r">
            <i className="sw" />
            {name}
            <b>{format(points[hover].v)}</b>
          </div>
          {compare?.[hover] !== undefined && (
            <div className="tip-r">
              <i className="sw cmp" />
              Previous
              <b>{format(compare[hover])}</b>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

export function Sparkline({ values, w = 72, h = 18 }: { values: number[]; w?: number; h?: number }) {
  if (values.length < 2) return <svg className="spark" width={w} height={h} aria-hidden="true" />
  const max = Math.max(...values), min = Math.min(...values)
  const span = max - min || 1
  const d = values.map((v, i) => `${i ? "L" : "M"}${((i / (values.length - 1)) * (w - 2) + 1).toFixed(1)},${(h - 1 - ((v - min) / span) * (h - 2)).toFixed(1)}`).join("")
  return (
    <svg className="spark" width={w} height={h} aria-hidden="true">
      <path d={d} />
    </svg>
  )
}

// Horizontal bars for the first metric of a non-time result; labels and values stay in text colors.
export function BarChart({ items, label, format }: { items: { key: string; v: number }[]; label: string; format: (v: number) => string }) {
  const [ref, { w }] = useSize<HTMLDivElement>()
  const max = Math.max(1, ...items.map((i) => i.v))
  const lw = Math.min(260, Math.round(w * 0.32)), vw = 72, row = 18
  const bw = Math.max(0, w - lw - vw - 16)
  return (
    <div className="chart bars" ref={ref} role="img" aria-label={label}>
      {w > 0 && (
        <svg width={w} height={items.length * row + 4} aria-hidden="true">
          {items.map((it, i) => (
            <g key={i} transform={`translate(0,${i * row + 2})`}>
              <text className="blabel" x={0} y={12}>
                {it.key.length > 40 ? it.key.slice(0, 39) + "…" : it.key}
              </text>
              <rect className="bar" x={lw + 8} y={3} width={Math.max(1, (it.v / max) * bw)} height={row - 6} rx={1} />
              <text className="tick" x={w} y={12} textAnchor="end">
                {format(it.v)}
              </text>
            </g>
          ))}
        </svg>
      )}
    </div>
  )
}
