"use no memo" // Hot path: memoization is hand-tuned here (useMemo + memo(Row)) and scroll state lives in refs.
// Virtualized data grid: renders only the visible rows and columns of up to ~100k rows.
// Sticky header (+ optional totals row) and first column, client or server sort, resizable and
// reorderable columns, keyboard navigation, range selection with Ctrl+C as TSV, inline share bars.
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react"
import { flushSync } from "react-dom"
import { cellText, isNumeric, type ColType } from "./fmt"

export type GridColumn = {
  key: string
  label: string
  type?: ColType
  width?: number
  // Draws a bar behind the value, scaled to the column maximum.
  bar?: boolean
}
export type GridSort = { key: string; desc: boolean }
export type GridRow = readonly unknown[]

export type DataGridProps = {
  columns: readonly GridColumn[]
  rows: readonly GridRow[]
  label: string
  // Controlled sort: the caller sorts rows itself (for example on the server) and gets header clicks here.
  sort?: GridSort | null
  onSort?: (s: GridSort) => void
  // Uncontrolled initial sort; the grid sorts locally.
  defaultSort?: GridSort | null
  totals?: readonly unknown[] | null
  // Called with the row and the key of the clicked column, on click (or double click, see activate) and Enter.
  onRowClick?: (row: GridRow, key: string) => void
  activate?: "click" | "dblclick"
  rowHeight?: number
  // Widen the first column to fill the viewport when the columns are narrower.
  fit?: boolean
  empty?: React.ReactNode
  className?: string
  // Called when the visible window comes within a screen of the last row (load the next page).
  onEnd?: () => void
}

// Opt-in timing for the perf page: each scroll-driven render is measured as "grid-scroll".
export const gridPerf = { on: false }

const OVER_ROWS = 8
const MIN_W = 44
// Wide enough for the header label (about 7px per character at 11.5px semibold).
const defaultWidth = (c: GridColumn, i: number) =>
  c.width ?? Math.max(c.label.length * 7 + 28, c.type === "time" ? 148 : isNumeric(c.type) ? (c.bar ? 128 : 92) : i === 0 ? 220 : 160)

type Cell = { r: number; c: number }

export function DataGrid(props: DataGridProps) {
  const { columns, rows, totals, onRowClick, activate = "click", rowHeight: rh = 24 } = props
  const scroller = useRef<HTMLDivElement>(null)
  const sig = columns.map((c) => c.key).join("\u0000")

  // Column order and widths survive data reloads while the column set stays the same.
  const [layout, setLayout] = useState<{ sig: string; order: string[]; widths: Record<string, number> }>(() => fresh())
  function fresh() {
    return { sig, order: columns.map((c) => c.key), widths: Object.fromEntries(columns.map((c, i) => [c.key, defaultWidth(c, i)])) }
  }
  const lay = layout.sig === sig ? layout : fresh()
  if (lay !== layout) setLayout(lay)

  const [size, setSize] = useState({ w: 1200, h: 640 })
  const byKey = useMemo(() => new Map(columns.map((c, i) => [c.key, { col: c, i }])), [columns])
  const cols = useMemo(() => {
    let x = 0
    const rest = lay.order.slice(1).reduce((s, k) => s + lay.widths[k], 0)
    return lay.order.map((k, j) => {
      const { col, i } = byKey.get(k)!
      const w = j === 0 && props.fit ? Math.max(lay.widths[k], size.w - rest - 1) : lay.widths[k]
      const out = { col, i, x, w, d: 0 }
      x += w
      return out
    })
  }, [lay, byKey, props.fit, size.w])
  const totalW = cols.length ? cols[cols.length - 1].x + cols[cols.length - 1].w : 0

  // Sorting: controlled (rows as given) or a local index permutation, never a copy of the rows.
  const [localSort, setLocalSort] = useState<GridSort | null>(props.defaultSort ?? null)
  const controlled = props.onSort !== undefined
  const sort = controlled ? (props.sort ?? null) : localSort
  const perm = useMemo(() => {
    if (controlled || !sort) return null
    const ci = byKey.get(sort.key)?.i
    if (ci === undefined) return null
    const idx = new Uint32Array(rows.length)
    for (let i = 0; i < idx.length; i++) idx[i] = i
    const d = sort.desc ? -1 : 1
    return idx.sort((a, b) => {
      const x = rows[a][ci] as number | string, y = rows[b][ci] as number | string
      return x === y ? a - b : x == null ? 1 : y == null ? -1 : x < y ? -d : d
    })
  }, [controlled, sort, rows, byKey])
  const rowAt = (r: number) => rows[perm ? perm[r] : r]

  // Kept identical while the maxima stay the same, so live data does not re-render unchanged rows.
  const lastMaxes = useRef(new Map<number, number>())
  const maxes = useMemo(() => {
    const m = new Map<number, number>()
    columns.forEach((c, i) => {
      if (!c.bar) return
      let mx = 0
      for (const row of rows) mx = Math.max(mx, Number(row[i]) || 0)
      m.set(i, mx)
    })
    const p = lastMaxes.current
    if (m.size === p.size && [...m].every(([k, v]) => p.get(k) === v)) return p
    return (lastMaxes.current = m)
  }, [columns, rows])

  // Viewport and the visible window. Scroll positions live in refs; state changes only when the window moves.
  const head = rh * (totals ? 2 : 1)
  const windowAt = (top: number, left: number, w: number, h: number) => {
    const r0 = Math.max(0, Math.floor(top / rh) - OVER_ROWS)
    const r1 = Math.min(rows.length, Math.ceil((top + h - head) / rh) + OVER_ROWS)
    const first = cols[0]?.w ?? 0
    let c0 = 1
    while (c0 < cols.length && cols[c0].x + cols[c0].w <= left + first) c0++
    let c1 = c0
    while (c1 < cols.length && cols[c1].x < left + w) c1++
    return { r0, r1, c0: Math.max(1, c0 - 1), c1: Math.min(cols.length, c1 + 1) }
  }
  const pos = useRef({ top: 0, left: 0 })
  const [, bump] = useState(0)
  const view = windowAt(pos.current.top, pos.current.left, size.w, size.h)
  const shown = useRef(view)
  shown.current = view
  const same = (a: typeof view, b: typeof view) => a.r0 === b.r0 && a.r1 === b.r1 && a.c0 === b.c0 && a.c1 === b.c1

  useLayoutEffect(() => {
    const el = scroller.current
    if (!el) return
    const ro = new ResizeObserver(() => el.clientWidth && setSize({ w: el.clientWidth, h: el.clientHeight }))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  const frame = useRef(0)
  const onScroll = () => {
    if (frame.current) return
    frame.current = requestAnimationFrame(() => {
      frame.current = 0
      const el = scroller.current
      if (!el) return
      pos.current = { top: el.scrollTop, left: el.scrollLeft }
      if (same(shown.current, windowAt(el.scrollTop, el.scrollLeft, size.w, size.h))) return
      if (gridPerf.on) performance.mark("grid-scroll-start")
      // Commit within this frame so the new rows are painted with the scroll.
      flushSync(() => bump((x) => x + 1))
      if (gridPerf.on) performance.measure("grid-scroll", "grid-scroll-start")
    })
  }
  useEffect(() => () => cancelAnimationFrame(frame.current), [])
  const { onEnd } = props
  const nearEnd = rows.length > 0 && view.r1 + (view.r1 - view.r0) >= rows.length
  useEffect(() => {
    if (nearEnd) onEnd?.()
  }, [nearEnd, rows.length, onEnd])

  // Selection: anchor..focus rectangle in display coordinates.
  const [sel, setSel] = useState<{ a: Cell; f: Cell } | null>(null)
  const n = rows.length
  const clamp = (c: Cell): Cell => ({ r: Math.max(0, Math.min(n - 1, c.r)), c: Math.max(0, Math.min(cols.length - 1, c.c)) })
  const rect = sel && {
    r0: Math.min(sel.a.r, sel.f.r),
    r1: Math.max(sel.a.r, sel.f.r),
    c0: Math.min(sel.a.c, sel.f.c),
    c1: Math.max(sel.a.c, sel.f.c),
  }

  const reveal = (c: Cell) => {
    const el = scroller.current
    if (!el) return
    const y = c.r * rh
    if (y < el.scrollTop) el.scrollTop = y
    else if (y + rh > el.scrollTop + el.clientHeight - head) el.scrollTop = y + rh - el.clientHeight + head
    if (c.c === 0) return
    const { x, w } = cols[c.c]
    const first = cols[0].w
    if (x - first < el.scrollLeft) el.scrollLeft = x - first
    else if (x + w > el.scrollLeft + el.clientWidth) el.scrollLeft = x + w - el.clientWidth
  }
  const move = (to: Cell, extend: boolean) => {
    const f = clamp(to)
    setSel((s) => ({ a: extend && s ? s.a : f, f }))
    reveal(f)
  }

  const copy = () => {
    if (!rect) return
    const lines: string[] = []
    for (let r = rect.r0; r <= rect.r1; r++) {
      const row = rowAt(r)
      const out: string[] = []
      for (let c = rect.c0; c <= rect.c1; c++) out.push(String(row[cols[c].i] ?? "").replace(/[\t\n]/g, " "))
      lines.push(out.join("\t"))
    }
    navigator.clipboard?.writeText(lines.join("\n"))
  }

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!n || !cols.length) return
    const f = sel?.f ?? { r: 0, c: 0 }
    const page = Math.max(1, Math.floor((size.h - head) / rh) - 1)
    const mod = e.ctrlKey || e.metaKey
    let to: Cell | null = null
    switch (e.key) {
      case "ArrowDown": to = { r: mod ? n - 1 : f.r + 1, c: f.c }; break
      case "ArrowUp": to = { r: mod ? 0 : f.r - 1, c: f.c }; break
      case "ArrowRight": to = { r: f.r, c: mod ? cols.length - 1 : f.c + 1 }; break
      case "ArrowLeft": to = { r: f.r, c: mod ? 0 : f.c - 1 }; break
      case "Home": to = mod ? { r: 0, c: 0 } : { r: f.r, c: 0 }; break
      case "End": to = mod ? { r: n - 1, c: cols.length - 1 } : { r: f.r, c: cols.length - 1 }; break
      case "PageDown": to = { r: f.r + page, c: f.c }; break
      case "PageUp": to = { r: f.r - page, c: f.c }; break
      case "Enter":
        if (sel && onRowClick) onRowClick(rowAt(sel.f.r), cols[sel.f.c].col.key)
        break
      case "Escape": setSel(null); break
      default:
        if (mod && e.key === "c") copy()
        else if (mod && e.key === "a") setSel({ a: { r: 0, c: 0 }, f: { r: n - 1, c: cols.length - 1 } })
        else return
    }
    e.preventDefault()
    if (to) move(to, e.shiftKey)
  }

  const cellAt = (e: React.MouseEvent): Cell | null => {
    const el = (e.target as HTMLElement).closest<HTMLElement>("[data-c]")
    const row = el?.parentElement?.dataset.r
    return el && row !== undefined ? { r: Number(row), c: Number(el.dataset.c) } : null
  }
  const onMouseDown = (e: React.MouseEvent) => {
    const c = cellAt(e)
    if (!c) return
    if (e.shiftKey) e.preventDefault()
    setSel((s) => ({ a: e.shiftKey && s ? s.a : c, f: c }))
  }
  const fire = (e: React.MouseEvent) => {
    const c = cellAt(e)
    if (c && onRowClick && !e.shiftKey) onRowClick(rowAt(c.r), cols[c.c].col.key)
  }

  const clickSort = (key: string) => {
    const s: GridSort = sort?.key === key ? { key, desc: !sort.desc } : { key, desc: isNumeric(byKey.get(key)?.col.type) }
    if (controlled) props.onSort!(s)
    else setLocalSort(s)
  }

  // Column resize and reorder (pointer drag on the header edge, native drag on the header).
  const resize = (key: string) => (e: React.PointerEvent<HTMLSpanElement>) => {
    e.preventDefault()
    e.stopPropagation()
    const start = e.clientX, w0 = lay.widths[key]
    const t = e.currentTarget
    t.setPointerCapture(e.pointerId)
    const mv = (ev: PointerEvent) =>
      setLayout((l) => ({ ...l, widths: { ...l.widths, [key]: Math.max(MIN_W, Math.round(w0 + ev.clientX - start)) } }))
    const up = () => (t.removeEventListener("pointermove", mv), t.removeEventListener("pointerup", up))
    t.addEventListener("pointermove", mv)
    t.addEventListener("pointerup", up)
  }
  const dragged = useRef<string | null>(null)
  const drop = (target: string) => {
    const from = dragged.current
    dragged.current = null
    if (!from || from === target) return
    setLayout((l) => {
      const order = l.order.filter((k) => k !== from)
      order.splice(order.indexOf(target) + (l.order.indexOf(from) < l.order.indexOf(target) ? 1 : 0), 0, from)
      return { ...l, order }
    })
  }

  const visible = useMemo<Col[]>(
    () => (cols.length ? [{ ...cols[0], d: 0 }, ...cols.slice(view.c0, view.c1).map((c, j) => ({ ...c, d: view.c0 + j }))] : []),
    [cols, view.c0, view.c1],
  )
  const gap = cols.length > 1 && view.c0 < cols.length ? cols[view.c0].x - cols[0].w : 0

  const body = []
  for (let r = view.r0; r < Math.min(view.r1, n); r++) {
    const inSel = rect && r >= rect.r0 && r <= rect.r1
    body.push(
      <Row
        // Slot keys: a row leaving the window hands its DOM to the row entering it, so fast scrolls patch text instead of rebuilding nodes.
        key={r % 1024}
        r={r}
        top={r * rh}
        row={rowAt(r)}
        cols={visible}
        gap={gap}
        maxes={maxes}
        s0={inSel ? rect.c0 : -1}
        s1={inSel ? rect.c1 : -1}
        active={sel && sel.f.r === r ? sel.f.c : -1}
      />,
    )
  }

  return (
    <div
      className={"dg" + (props.className ? " " + props.className : "")}
      role="grid"
      aria-label={props.label}
      aria-rowcount={n + 1}
      aria-colcount={cols.length}
      tabIndex={0}
      onKeyDown={onKeyDown}
      style={{ "--rh": rh + "px" } as React.CSSProperties}
    >
      <div className="dg-scroll" ref={scroller} onScroll={onScroll} onMouseDown={onMouseDown} onClick={activate === "click" ? fire : undefined} onDoubleClick={activate === "dblclick" ? fire : undefined}>
        <div className="dg-sizer" style={{ width: totalW, height: head + n * rh }}>
          <div className="dg-head" role="rowgroup" style={{ width: totalW }}>
            <div className="dg-row" role="row" aria-rowindex={1}>
              {visible.map((c, k) => {
                const sorted = sort?.key === c.col.key
                return (
                  <div
                    key={c.col.key}
                    role="columnheader"
                    aria-sort={sorted ? (sort.desc ? "descending" : "ascending") : undefined}
                    className={"dg-h" + (isNumeric(c.col.type) ? " num" : "") + (k === 0 ? " pin" : "")}
                    style={{ width: c.w, marginLeft: k === 1 ? gap : undefined }}
                    draggable
                    onDragStart={(e) => ((dragged.current = c.col.key), e.dataTransfer.setData("text/plain", c.col.label))}
                    onDragOver={(e) => e.preventDefault()}
                    onDrop={() => drop(c.col.key)}
                    onClick={() => clickSort(c.col.key)}
                    title={c.col.label}
                  >
                    <span className="dg-label">{c.col.label}</span>
                    {sorted && <span className="dg-sort" aria-hidden="true">{sort.desc ? "↓" : "↑"}</span>}
                    <span className="dg-resize" onPointerDown={resize(c.col.key)} onClick={(e) => e.stopPropagation()} draggable={false} />
                  </div>
                )
              })}
            </div>
            {totals && (
              <div className="dg-row dg-totals" role="row">
                {visible.map((c, k) => (
                  <div key={c.col.key} role="gridcell" className={"dg-c" + (isNumeric(c.col.type) ? " num" : "") + (k === 0 ? " pin" : "")} style={{ width: c.w, marginLeft: k === 1 ? gap : undefined }}>
                    {k === 0 && totals[c.i] == null ? "Total" : cellText(c.col.type, totals[c.i])}
                  </div>
                ))}
              </div>
            )}
          </div>
          <div className="dg-body" role="rowgroup" style={{ height: n * rh }}>
            {body}
          </div>
        </div>
        {n === 0 && <div className="dg-empty">{props.empty ?? "No rows"}</div>}
      </div>
    </div>
  )
}

type Col = { col: GridColumn; i: number; x: number; w: number; d: number }
const Row = memo(function Row(p: {
  r: number
  top: number
  row: GridRow
  cols: Col[]
  gap: number
  maxes: Map<number, number>
  s0: number
  s1: number
  active: number
}) {
  return (
    <div className="dg-row" role="row" aria-rowindex={p.r + 2} data-r={p.r} style={{ top: p.top }}>
      {p.cols.map((c, k) => {
        const dc = c.d
        const v = p.row[c.i]
        const num = isNumeric(c.col.type)
        let cls = "dg-c"
        if (num) cls += " num"
        if (k === 0) cls += " pin"
        if (dc >= p.s0 && dc <= p.s1) cls += " sel"
        if (dc === p.active) cls += " act"
        const mx = c.col.bar ? p.maxes.get(c.i) : undefined
        if (mx) cls += " has-bar"
        return (
          <div key={c.col.key} role="gridcell" data-c={dc} className={cls} style={{ width: c.w, marginLeft: k === 1 ? p.gap : undefined }}>
            {mx ? <span className="dg-bar" style={{ width: `${(Number(v) / mx) * 100}%` }} /> : null}
            {cellText(c.col.type, v)}
          </div>
        )
      })}
    </div>
  )
})
