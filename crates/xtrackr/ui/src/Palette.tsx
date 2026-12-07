// Cmd/Ctrl+K command palette: a modal dialog with a filter input and a keyboard-driven list.
import { useEffect, useRef, useState } from "react"

export type Command = { group: string; label: string; hint?: string; run: () => void }

export function Palette({ commands, onClose }: { commands: Command[]; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const list = useRef<HTMLUListElement>(null)
  const [q, setQ] = useState("")
  const [at, setAt] = useState(0)
  useEffect(() => {
    dialog.current?.showModal?.()
  }, [])
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const shown = commands.filter((c) => {
    const s = (c.group + " " + c.label + " " + (c.hint ?? "")).toLowerCase()
    return words.every((w) => s.includes(w))
  })
  const sel = Math.min(at, shown.length - 1)
  const run = (c: Command | undefined) => {
    if (!c) return
    onClose()
    c.run()
  }
  const onKey = (e: React.KeyboardEvent) => {
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0
    if (step) {
      e.preventDefault()
      const n = (sel + step + shown.length) % Math.max(1, shown.length)
      setAt(n)
      list.current?.children[n]?.scrollIntoView({ block: "nearest" })
    } else if (e.key === "Enter") {
      e.preventDefault()
      run(shown[sel])
    }
  }
  return (
    <dialog ref={dialog} className="palette" aria-label="Commands" onClose={onClose} onClick={(e) => e.target === dialog.current && onClose()}>
      <input
        autoFocus
        placeholder="Type a command or a view"
        value={q}
        onChange={(e) => (setQ(e.target.value), setAt(0))}
        onKeyDown={onKey}
        role="combobox"
        aria-expanded="true"
        aria-controls="palette-list"
        aria-activedescendant={shown[sel] ? `cmd-${sel}` : undefined}
      />
      <ul id="palette-list" ref={list} role="listbox">
        {shown.map((c, i) => (
          <li
            key={c.group + c.label + c.hint}
            id={`cmd-${i}`}
            role="option"
            aria-selected={i === sel}
            onPointerMove={() => i !== sel && setAt(i)}
            onClick={() => run(c)}
          >
            <span className="cmd-group">{c.group}</span>
            <span className="grow">{c.label}</span>
            {c.hint && <span className="cmd-hint">{c.hint}</span>}
          </li>
        ))}
        {shown.length === 0 && <li className="muted">No matching command</li>}
      </ul>
    </dialog>
  )
}
