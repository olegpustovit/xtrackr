// Global filters: chips in the top bar (with an add form in a popover) and editable rows for the Explore builder.
import { useRef } from "react"
import type { Filter } from "./api"
import { DIM_LABELS, OP_LABELS, cellText, colType, label } from "./fmt"
import { addFilter, filterParam, filtersOf, removeFilter, setParams } from "./state"

const DIMS = Object.keys(DIM_LABELS).filter((d) => d !== "time")
const OPS = Object.keys(OP_LABELS)

const chipText = (f: Filter) => (f.op === "eq" || f.op === "neq" ? cellText(colType(f.dim), f.value) : f.value)

export function FilterBar({ params }: { params: URLSearchParams }) {
  const filters = filtersOf(params)
  const pop = useRef<HTMLDivElement>(null)
  const add = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    const f = Object.fromEntries(new FormData(e.currentTarget)) as Filter
    if (!f.value.trim()) return
    addFilter({ ...f, value: f.value.trim() })
    e.currentTarget.reset()
    pop.current?.hidePopover?.()
  }
  // Popovers live in the top layer (fixed); put this one under its button.
  const place = (e: React.ToggleEvent<HTMLDivElement>) => {
    const b = document.querySelector('[popovertarget="filter-pop"]')
    if (e.newState !== "open" || !b) return
    const r = b.getBoundingClientRect()
    e.currentTarget.style.top = `${r.bottom + 4}px`
    e.currentTarget.style.left = `${Math.min(r.left, innerWidth - 560)}px`
  }
  return (
    <div className="filters" aria-label="Filters" role="group">
      {filters.map((f, i) => (
        <span key={filterParam(f)} className="chip">
          <span className="chip-dim">{label(f.dim)}</span>
          <span className="chip-op">{OP_LABELS[f.op] ?? f.op}</span>
          <span className="chip-val">{chipText(f)}</span>
          <button type="button" aria-label={`Remove filter ${label(f.dim)} ${f.value}`} onClick={() => removeFilter(i)}>
            ×
          </button>
        </span>
      ))}
      <button type="button" className="ghost add-filter" popoverTarget="filter-pop">
        + Filter
      </button>
      {filters.length > 1 && (
        <button type="button" className="ghost" onClick={() => setParams({ f: undefined })}>
          Clear
        </button>
      )}
      <div ref={pop} id="filter-pop" className="pop" popover="auto" onBeforeToggle={place}>
        <form className="filter-form" onSubmit={add}>
          <select name="dim" aria-label="Dimension" defaultValue="page">
            {DIMS.map((d) => (
              <option key={d} value={d}>
                {DIM_LABELS[d]}
              </option>
            ))}
          </select>
          <select name="op" aria-label="Operator" defaultValue="eq">
            {OPS.map((o) => (
              <option key={o} value={o}>
                {OP_LABELS[o]}
              </option>
            ))}
          </select>
          <input name="value" aria-label="Value" placeholder="Value" autoComplete="off" spellCheck={false} />
          <button type="submit" className="primary">
            Add
          </button>
        </form>
      </div>
    </div>
  )
}

// One editable filter per row, written to the URL on change (value on blur or Enter).
export function FilterRows({ filters, dims }: { filters: Filter[]; dims: string[] }) {
  const write = (next: Filter[]) => setParams({ f: next.map(filterParam) })
  const set = (i: number, patch: Partial<Filter>) => write(filters.map((f, k) => (k === i ? { ...f, ...patch } : f)))
  return (
    <div className="frows">
      {filters.map((f, i) => (
        <div className="frow" key={i + filterParam(f)}>
          <select aria-label="Dimension" value={f.dim} onChange={(e) => set(i, { dim: e.target.value })}>
            {dims.map((d) => (
              <option key={d} value={d}>
                {label(d)}
              </option>
            ))}
          </select>
          <select aria-label="Operator" value={f.op} onChange={(e) => set(i, { op: e.target.value })}>
            {OPS.map((o) => (
              <option key={o} value={o}>
                {OP_LABELS[o]}
              </option>
            ))}
          </select>
          <input
            aria-label="Value"
            defaultValue={f.value}
            spellCheck={false}
            onBlur={(e) => e.target.value !== f.value && e.target.value.trim() && set(i, { value: e.target.value.trim() })}
            onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), e.currentTarget.blur())}
          />
          <button type="button" className="ghost icon" aria-label="Remove filter" onClick={() => write(filters.filter((_, k) => k !== i))}>
            ×
          </button>
        </div>
      ))}
      <button type="button" className="ghost" onClick={() => write([...filters, { dim: "country", op: "eq", value: "US" }])}>
        + Add filter
      </button>
    </div>
  )
}
