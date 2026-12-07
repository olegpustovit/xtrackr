// Two panes with a draggable 1px divider. The split is a fraction kept in localStorage under `id`.
// While dragging, the grid template is written straight to the element; React state is set once on release.
import { useRef, useState } from "react"

export function Split({
  id,
  dir = "row",
  initial = 0.5,
  min = 120,
  children,
}: {
  id: string
  dir?: "row" | "column"
  initial?: number
  min?: number
  // A null second child hides the divider and lets the first fill the space (the first stays mounted).
  children: [React.ReactNode, React.ReactNode]
}) {
  const key = "xt.split." + id
  const [frac, setFrac] = useState(() => Number(localStorage.getItem(key)) || initial)
  const box = useRef<HTMLDivElement>(null)
  const tpl = (f: number) => `minmax(${min}px, ${f}fr) 1px minmax(${min}px, ${1 - f}fr)`
  const prop = dir === "row" ? "gridTemplateColumns" : "gridTemplateRows"

  const drag = (e: React.PointerEvent<HTMLDivElement>) => {
    const el = box.current
    if (!el) return
    e.preventDefault()
    const r = el.getBoundingClientRect()
    const handle = e.currentTarget
    handle.setPointerCapture(e.pointerId)
    let f = frac
    const mv = (ev: PointerEvent) => {
      const total = dir === "row" ? r.width : r.height
      const at = dir === "row" ? ev.clientX - r.left : ev.clientY - r.top
      f = Math.min(1 - min / total, Math.max(min / total, at / total))
      el.style[prop] = tpl(f)
    }
    const up = () => {
      handle.removeEventListener("pointermove", mv)
      handle.removeEventListener("pointerup", up)
      setFrac(f)
      localStorage.setItem(key, String(f))
    }
    handle.addEventListener("pointermove", mv)
    handle.addEventListener("pointerup", up)
  }
  const nudge = (e: React.KeyboardEvent) => {
    const step = e.key === (dir === "row" ? "ArrowLeft" : "ArrowUp") ? -0.05 : e.key === (dir === "row" ? "ArrowRight" : "ArrowDown") ? 0.05 : 0
    if (!step) return
    e.preventDefault()
    const f = Math.min(0.9, Math.max(0.1, frac + step))
    setFrac(f)
    localStorage.setItem(key, String(f))
  }

  return (
    <div ref={box} className={"split split-" + dir} style={{ [prop]: children[1] ? tpl(frac) : "minmax(0, 1fr)" }}>
      <div className="pane-slot">{children[0]}</div>
      {children[1] && (
        <div
          className="divider"
          role="separator"
          aria-orientation={dir === "row" ? "vertical" : "horizontal"}
          aria-valuenow={Math.round(frac * 100)}
          tabIndex={0}
          onPointerDown={drag}
          onKeyDown={nudge}
          onDoubleClick={() => (setFrac(initial), localStorage.removeItem(key))}
        />
      )}
      {children[1] && <div className="pane-slot">{children[1]}</div>}
    </div>
  )
}
