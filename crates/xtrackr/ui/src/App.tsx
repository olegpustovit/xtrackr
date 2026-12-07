import { useEffect, useState } from "react"
import { api, Unauthorized, type Report as ReportData, type Row } from "./api"
import { Chart } from "./Chart"
import { count, fillDays, money, range } from "./report"

export function App() {
  const [view, setView] = useState<"loading" | "login" | "report">("loading")
  const [sites, setSites] = useState<string[]>([])
  const [error, setError] = useState("")

  // Any 401 sends the owner back to the login form.
  const onError = (e: unknown) => {
    if (e instanceof Unauthorized) setView("login")
    else setError(e instanceof Error ? e.message : String(e))
  }

  const loadSites = () =>
    api<string[]>("/api/sites").then((s) => {
      setSites(s)
      setError("")
      setView("report")
    }, onError)

  useEffect(() => {
    loadSites()
  }, [])

  const logout = () => api("/api/logout", {}).then(() => setView("login"), onError)

  return (
    <main>
      <header>
        <h1>xtrackr</h1>
        {view === "report" && (
          <button type="button" className="link" onClick={logout}>
            Log out
          </button>
        )}
      </header>
      {error && <p role="alert" className="error">{error}</p>}
      {view === "login" && <Login onDone={loadSites} />}
      {view === "report" && <Report sites={sites} onError={onError} />}
    </main>
  )
}

function Login({ onDone }: { onDone: () => void }) {
  const [token, setToken] = useState("")
  const [error, setError] = useState("")
  const [busy, setBusy] = useState(false)

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError("")
    try {
      await api("/api/login", { token })
      onDone()
    } catch (err) {
      setError(err instanceof Unauthorized ? "Wrong token" : err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="login" onSubmit={submit}>
      <label htmlFor="token">Admin token</label>
      <input
        id="token"
        type="password"
        autoComplete="current-password"
        required
        value={token}
        onChange={(e) => setToken(e.target.value)}
      />
      {error && <p role="alert" className="error">{error}</p>}
      <button type="submit" disabled={busy}>
        Log in
      </button>
    </form>
  )
}

const presets = [7, 30, 90]

function Report({ sites, onError }: { sites: string[]; onError: (e: unknown) => void }) {
  const [site, setSite] = useState(sites[0] ?? "")
  const [days, setDays] = useState(30)
  const [data, setData] = useState<{ key: string; report: ReportData } | null>(null)
  const { from, to } = range(days)
  const key = `site=${encodeURIComponent(site)}&from=${from}&to=${to}`

  useEffect(() => {
    if (!site) return
    let live = true
    api<ReportData>(`/api/report?${key}`).then((report) => live && setData({ key, report }), (e) => live && onError(e))
    return () => {
      live = false
    }
  }, [key])

  if (sites.length === 0) return <p className="muted">No sites yet.</p>
  const report = data?.report
  const t = report?.totals

  return (
    <>
      <div className="controls">
        <label>
          Site{" "}
          <select value={site} onChange={(e) => setSite(e.target.value)}>
            {sites.map((s) => (
              <option key={s}>{s}</option>
            ))}
          </select>
        </label>
        <div className="presets" role="group" aria-label="Date range">
          {presets.map((n) => (
            <button key={n} type="button" aria-pressed={n === days} onClick={() => setDays(n)}>
              {n} days
            </button>
          ))}
        </div>
        {data?.key !== key && <span className="muted">Loading…</span>}
      </div>
      {report && t && (
        <>
          <dl className="tiles">
            <Tile label="Pageviews" value={count(t.pageviews)} />
            <Tile label="Visitors" value={count(t.visitors)} />
            <Tile label="Sessions" value={count(t.sessions)} />
            <Tile label="Conversions" value={count(t.conversions)} />
            <Tile label="Revenue" value={money(t.revenue_cents)} />
          </dl>
          <Chart days={fillDays(report.days, from, to)} />
          <div className="tables">
            <Table title="Top pages" rows={report.pages} />
            <Table title="Referrers" rows={report.referrers} />
            <Table title="UTM sources" rows={report.utm_sources} />
            <Table title="Events" rows={report.events} />
          </div>
        </>
      )}
    </>
  )
}

function Tile({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  )
}

function Table({ title, rows }: { title: string; rows: Row[] }) {
  return (
    <section>
      <h2>{title}</h2>
      {rows.length === 0 ? (
        <p className="muted">None</p>
      ) : (
        <table>
          <tbody>
            {rows.map((r) => (
              <tr key={r.key}>
                <td>{r.key || "(none)"}</td>
                <td className="num">{count(r.count)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  )
}
