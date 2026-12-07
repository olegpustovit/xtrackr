// Funnels: 2 to 8 ordered steps (a page or an event, "is" or "contains") within a window, over the selected range.
// The last run lives in the URL: repeated ?st=kind:op:value in order, and ?fw=<window seconds> (absent: same session).
import { useState } from "react"
import { api } from "./api"
import type { View } from "./App"
import { DataGrid, type GridColumn } from "./DataGrid"
import { count, percent } from "./fmt"
import { Split } from "./Split"
import { filtersOf, setParams, stampOf, useData } from "./state"
import { NoSite, Pane } from "./ui"

export type Step = { kind: "page" | "event"; op: "eq" | "contains"; value: string }
type Result = { steps: { label: string; sessions: number }[] }

const DEFAULT: Step[] = [
  { kind: "page", op: "eq", value: "/" },
  { kind: "page", op: "eq", value: "/pricing" },
  { kind: "page", op: "eq", value: "/signup" },
  { kind: "event", op: "eq", value: "signup" },
]
const WINDOWS = [["", "Same session"], ["3600", "1 hour"], ["86400", "1 day"], ["604800", "7 days"]] as const

const stepParam = (s: Step) => `${s.kind}:${s.op}:${s.value}`
export function stepsOf(p: URLSearchParams): Step[] {
  const steps = p.getAll("st").flatMap((s) => {
    const m = /^(page|event):(eq|contains):(.+)$/s.exec(s)
    return m ? [{ kind: m[1], op: m[2], value: m[3] } as Step] : []
  })
  return steps.length >= 2 ? steps.slice(0, 8) : DEFAULT
}
const windowOf = (p: URLSearchParams) => WINDOWS.find(([v]) => v === p.get("fw"))?.[0] ?? ""
export const stepLabel = (s: Step) => `${s.kind === "page" ? "Page" : "Event"} ${s.op === "contains" ? "contains " : ""}${s.value}`

// Conversion from the previous step and from the first; 0 when the base is 0.
export function funnelRows(counts: number[]) {
  return counts.map((n, i) => ({
    n,
    fromPrev: i === 0 ? (n ? 1 : 0) : counts[i - 1] ? n / counts[i - 1] : 0,
    fromStart: counts[0] ? n / counts[0] : 0,
    dropped: i === 0 ? 0 : counts[i - 1] - n,
  }))
}

const COLUMNS: GridColumn[] = [
  { key: "step", label: "Step", width: 260 },
  { key: "n", label: "Reached", type: "int" },
  { key: "prev", label: "From previous", type: "percent", width: 120 },
  { key: "start", label: "From start", type: "percent", bar: true, width: 128 },
  { key: "dropped", label: "Dropped", type: "int" },
]

export function Funnels({ site, range, params }: View) {
  const run = stepsOf(params)
  const win = windowOf(params)
  const runKey = JSON.stringify([run, win])
  const [draft, setDraft] = useState({ base: runKey, steps: run, win })
  // The URL changed from outside (back button, a shared link): start over from it.
  const d = draft.base === runKey ? draft : { base: runKey, steps: run, win }
  if (draft.base !== runKey) setDraft(d)
  const edit = (patch: Partial<typeof d>) => setDraft({ ...d, ...patch })
  const setStep = (i: number, patch: Partial<Step>) => edit({ steps: d.steps.map((s, k) => (k === i ? { ...s, ...patch } : s)) })
  const dirty = JSON.stringify([d.steps, d.win]) !== runKey
  const valid = d.steps.every((s) => s.value.trim())

  const key = site ? JSON.stringify(["funnel", site, range.from, range.to, run, win]) : null
  const res = useData<Result>(key, () =>
    api<Result>("/api/insights/funnel", "POST", { site, from: stampOf(range.from), to: stampOf(range.to), steps: run, window: win ? Number(win) : null }),
  )
  if (!site) return <NoSite />

  const submit = (e: React.FormEvent) => {
    e.preventDefault()
    if (!valid) return
    setParams({ st: d.steps.map((s) => stepParam({ ...s, value: s.value.trim() })), fw: d.win || undefined })
  }
  const rows = res.data ? funnelRows(res.data.steps.map((s) => s.sessions)) : []
  const unit = win ? "visitors" : "sessions"
  const ignored = filtersOf(params).length > 0

  const builder = (
    <Pane title="Funnel steps" className="builder">
      <form onSubmit={submit}>
        <fieldset>
          <legend>Steps, in order</legend>
          <ol className="frows steps">
            {d.steps.map((s, i) => (
              <li className="frow step" key={i}>
                <span className="step-n">{i + 1}</span>
                <select aria-label={`Step ${i + 1} kind`} value={s.kind} onChange={(e) => setStep(i, { kind: e.target.value as Step["kind"] })}>
                  <option value="page">Page</option>
                  <option value="event">Event</option>
                </select>
                <select aria-label={`Step ${i + 1} match`} value={s.op} onChange={(e) => setStep(i, { op: e.target.value as Step["op"] })}>
                  <option value="eq">is</option>
                  <option value="contains">contains</option>
                </select>
                <input
                  aria-label={`Step ${i + 1} value`}
                  value={s.value}
                  placeholder={s.kind === "page" ? "/path" : "event name"}
                  spellCheck={false}
                  aria-invalid={!s.value.trim()}
                  onChange={(e) => setStep(i, { value: e.target.value })}
                />
                <button type="button" className="ghost icon" aria-label={`Remove step ${i + 1}`} disabled={d.steps.length <= 2} onClick={() => edit({ steps: d.steps.filter((_, k) => k !== i) })}>
                  ×
                </button>
              </li>
            ))}
          </ol>
          {d.steps.length < 8 && (
            <button type="button" className="ghost" onClick={() => edit({ steps: [...d.steps, { kind: "page", op: "eq", value: "" }] })}>
              + Add step
            </button>
          )}
        </fieldset>
        <fieldset>
          <legend>Complete within</legend>
          <select aria-label="Window" value={d.win} onChange={(e) => edit({ win: e.target.value as typeof d.win })}>
            {WINDOWS.map(([v, l]) => (
              <option key={v} value={v}>
                {l}
              </option>
            ))}
          </select>
        </fieldset>
        <div className="run">
          <button type="submit" className="primary" disabled={!valid}>
            Run <kbd>Enter</kbd>
          </button>
          {!valid ? <span className="error">Fill in every step</span> : dirty && <span className="muted">Changes not run yet</span>}
        </div>
        <p className="hint">Steps must happen in this order. Counts {win ? "visitors" : "sessions"} that reach each step.</p>
      </form>
    </Pane>
  )

  const status = (
    <span className="status">
      {ignored && <span>Global filters do not apply</span>}
      {res.loading && <span>Running…</span>}
      {res.error && <span className="error">{res.error}</span>}
      {rows.length > 0 && <span>{percent(rows[rows.length - 1].fromStart)} overall</span>}
    </span>
  )

  return (
    <div className={"funnels" + (res.loading ? " loading" : "")}>
      <Split id="funnels" initial={0.26} min={300}>
        {builder}
        <Split id="funnels-result" dir="column" initial={0.42} min={120}>
          <Pane title={`Funnel, ${unit}`} actions={status}>
            {res.data && <Bars steps={run} rows={rows} unit={unit} />}
          </Pane>
          <Pane title="Steps" className="result">
            <DataGrid
              label="Funnel steps"
              columns={COLUMNS}
              rows={rows.map((r, i) => [`${i + 1}. ${stepLabel(run[i] ?? DEFAULT[0])}`, r.n, r.fromPrev, r.fromStart, r.dropped])}
              fit
              empty={res.data ? "No steps" : ""}
            />
          </Pane>
        </Split>
      </Split>
    </div>
  )
}

// Aligned horizontal bars: the light part is what the previous step had, the solid part what reached this one.
function Bars({ steps, rows, unit }: { steps: Step[]; rows: ReturnType<typeof funnelRows>; unit: string }) {
  if (!rows[0]?.n) return <p className="muted pad">No {unit} reached the first step in this range.</p>
  return (
    <div className="fbars" role="img" aria-label={rows.map((r, i) => `${stepLabel(steps[i])}: ${r.n}`).join(", ")}>
      <div className="fbar fhead" aria-hidden="true">
        <span />
        <span>Step</span>
        <span />
        <span className="num">Reached</span>
        <span className="num">From prev.</span>
        <span className="num">From start</span>
      </div>
      {rows.map((r, i) => (
        <div className="fbar" key={i}>
          <span className="num step-n">{i + 1}</span>
          <span className="ellipsis" title={stepLabel(steps[i])}>
            <span className="muted">{steps[i].kind === "page" ? "Page" : "Event"}</span> {steps[i].op === "contains" && <span className="muted">contains </span>}
            <span className="mono">{steps[i].value}</span>
          </span>
          <span className="ftrack">
            {i > 0 && <i className="fprev" style={{ width: `${rows[i - 1].fromStart * 100}%` }} />}
            <i className="fnow" style={{ width: `${r.fromStart * 100}%` }} />
          </span>
          <span className="num">{count(r.n)}</span>
          <span className="num muted">{i ? percent(r.fromPrev) : ""}</span>
          <span className="num">{percent(r.fromStart)}</span>
        </div>
      ))}
    </div>
  )
}
