import { useState } from "react"

// Labelled form control with an optional hint and an inline error under it.
export function Field({ label, hint, error, children }: { label: string; hint?: string; error?: string; children: React.ReactNode }) {
  return (
    <label className="field">
      <span className="label">{label}</span>
      {children}
      {hint && !error && <span className="hint">{hint}</span>}
      {error && (
        <span className="error" role="alert">
          {error}
        </span>
      )}
    </label>
  )
}

export const Err = ({ text }: { text: string }) =>
  text ? (
    <p className="error" role="alert">
      {text}
    </p>
  ) : null

// A destructive action that asks inline before it runs.
export function Confirm({
  label,
  question,
  action = label,
  busy,
  onConfirm,
  quiet = true,
}: {
  label: string
  question: string
  action?: string
  busy?: boolean
  onConfirm: () => void
  quiet?: boolean
}) {
  const [asking, setAsking] = useState(false)
  if (!asking)
    return (
      <button type="button" className={quiet ? "ghost destructive small" : ""} onClick={() => setAsking(true)} disabled={busy}>
        {label}
      </button>
    )
  return (
    <span className="confirm" role="group" aria-label={question}>
      <span className="confirm-q">{question}</span>
      <span className="confirm-actions">
        <button type="button" className="small" onClick={() => setAsking(false)} autoFocus>
          Cancel
        </button>
        <button
          type="button"
          className="danger small"
          disabled={busy}
          onClick={() => {
            setAsking(false)
            onConfirm()
          }}
        >
          {action}
        </button>
      </span>
    </span>
  )
}

export function Copy({ text }: { text: string }) {
  const [done, setDone] = useState(false)
  const copy = () =>
    navigator.clipboard.writeText(text).then(() => {
      setDone(true)
      setTimeout(() => setDone(false), 1500)
    })
  return (
    <button type="button" className="small copy" onClick={copy} aria-live="polite">
      {done ? "Copied" : "Copy"}
    </button>
  )
}

// Monospace block with a copy button.
export function Code({ text }: { text: string }) {
  return (
    <div className="code">
      <pre>
        <code>{text}</code>
      </pre>
      <Copy text={text} />
    </div>
  )
}

export const Chevron = () => (
  <svg className="chev" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
    <path d="M3 4.5 6 7.5 9 4.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
)

// A titled region of the screen: hairline-separated, header with optional actions, scrolling body.
export function Pane({ title, actions, className, children }: { title: React.ReactNode; actions?: React.ReactNode; className?: string; children: React.ReactNode }) {
  return (
    <section className={"pane" + (className ? " " + className : "")}>
      <header className="pane-head">
        <h2>{title}</h2>
        {actions}
      </header>
      <div className="pane-body">{children}</div>
    </section>
  )
}

// Small segmented control (tabs inside pane headers, granularity, chart metric).
export function Seg<T extends string>({ value, options, onChange, label }: { value: T; options: readonly (readonly [T, string])[]; onChange: (v: T) => void; label: string }) {
  return (
    <div className="seg" role="group" aria-label={label}>
      {options.map(([v, l]) => (
        <button key={v} type="button" aria-pressed={v === value} onClick={() => onChange(v)}>
          {l}
        </button>
      ))}
    </div>
  )
}

// Required by the DB-IP Lite licence wherever geo data is shown.
export const GeoCredit = () => (
  <p className="credit">
    IP geolocation by{" "}
    <a className="text-link" href="https://db-ip.com" target="_blank" rel="noopener">
      DB-IP
    </a>{" "}
    (db-ip.com), CC BY 4.0
  </p>
)

export const NoSite = () => <p className="muted pad">Pick a site in the top bar.</p>
