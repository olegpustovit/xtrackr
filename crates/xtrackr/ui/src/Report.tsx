"use no memo" // Renders once per fetched report; the chart below keeps the compiler for hover.
import { useEffect, useState } from "react"
import { api, type Report as Data, type Row, type Workspace } from "./api"
import type { Ctx } from "./App"
import { Chart, Heatmap } from "./Chart"
import { AddSite } from "./Settings"
import { navigate, onLink } from "./route"
import { count, dayLabel, delta, fillDays, money, presets, range as dates, share, short } from "./report"

type Props = {
  ctx: Ctx
  ws: Workspace | undefined
  site: string | undefined
  range: string
  link: (page: string, extra?: Record<string, string | undefined>) => string
}

export function Report({ ctx, ws, site, range, link }: Props) {
  const days = presets.find((p) => p.key === range)?.days ?? 30
  const { from, to } = dates(days)
  const key = site ? `/api/report?site=${encodeURIComponent(site)}&from=${from}&to=${to}` : ""
  const [data, setData] = useState<{ key: string; report: Data } | null>(null)
  const [error, setError] = useState("")

  useEffect(() => {
    if (!key) return
    let live = true
    setError("")
    api<Data>(key).then(
      (report) => live && setData({ key, report }),
      (e) => live && setError(ctx.fail(e)),
    )
    return () => {
      live = false
    }
  }, [key])

  if (!ws)
    return (
      <Empty title="No workspace yet" text="Create a workspace to start tracking a site.">
        <a className="button primary" href={link("settings")} onClick={onLink}>
          Create a workspace
        </a>
      </Empty>
    )
  if (!site)
    return (
      <Empty title={`${ws.name} has no sites yet`} text="Add the hostname you want to track. The install snippet comes next.">
        {ws.role === "owner" ? (
          <AddSite ctx={ctx} ws={ws} onAdded={(host) => navigate(link("settings", { site: host, install: host }))} />
        ) : (
          <p className="muted">Ask a workspace owner to add one.</p>
        )}
      </Empty>
    )

  const r = data?.report
  const filled = r ? fillDays(r.days, from, to) : []
  const last = dayLabel(filled.at(-1)?.day ?? dates(days).to)
  const noData = r && r.totals.pageviews === 0 && r.events.length === 0
  return (
    <div className={data && data.key !== key ? "report stale" : "report"} aria-busy={!r || data?.key !== key}>
      <header className="page-head">
        <h1>{site}</h1>
        <p>
          {days === 1 ? `Today, ${dayLabel(from)}` : `${dayLabel(from)} – ${last}`} · UTC
        </p>
      </header>
      {error && (
        <p className="banner" role="alert">
          {error}
        </p>
      )}
      {!r ? (
        !error && <Skeleton />
      ) : (
        <>
          <dl className="kpis">
            <Kpi label="Visitors" now={r.totals.visitors} prev={r.previous.visitors} />
            <Kpi label="Pageviews" now={r.totals.pageviews} prev={r.previous.pageviews} />
            <Kpi label="Sessions" now={r.totals.sessions} prev={r.previous.sessions} />
            <Kpi label="Conversions" now={r.totals.conversions} prev={r.previous.conversions} />
            <Kpi label="Revenue" now={r.totals.revenue_cents} prev={r.previous.revenue_cents} format={money} />
          </dl>
          {noData ? (
            <Empty title="No data in this range" text={`xtrackr has not recorded any pageviews for ${site} in this range. If you added the site recently, check that the install snippet is on every page.`}>
              {ws.role === "owner" ? (
                <a className="button primary" href={link("settings", { install: site })} onClick={onLink}>
                  View install snippet
                </a>
              ) : (
                range !== "90d" && (
                  <a className="button" href={link("", { range: "90d" })} onClick={onLink}>
                    Show the last 90 days
                  </a>
                )
              )}
            </Empty>
          ) : (
            <>
              <section className="block">
                <Chart days={filled} />
              </section>
              <div className="cols">
                <List title="Top pages" col="Page" unit="Pageviews" rows={r.pages} />
                <List title="Referrers" col="Source" unit="Pageviews" rows={r.referrers} blank="Direct / none" />
                <List title="UTM sources" col="Source" unit="Pageviews" rows={r.utm_sources} />
                <List title="Events" col="Event" unit="Count" rows={r.events} />
              </div>
              <section className="block">
                <Heatmap hours={r.hours} />
              </section>
            </>
          )}
        </>
      )}
    </div>
  )
}

function Empty({ title, text, children }: { title: string; text: string; children?: React.ReactNode }) {
  return (
    <section className="empty">
      <h2>{title}</h2>
      <p>{text}</p>
      {children && <div className="empty-action">{children}</div>}
    </section>
  )
}

function Skeleton() {
  return (
    <div aria-label="Loading report">
      <div className="kpis">
        {[0, 1, 2, 3, 4].map((i) => (
          <div key={i} className="kpi">
            <span className="sk" style={{ width: 64, height: 14 }} />
            <span className="sk" style={{ width: 96, height: 28, marginTop: 8 }} />
            <span className="sk" style={{ width: 72, height: 14, marginTop: 8 }} />
          </div>
        ))}
      </div>
      <section className="block">
        <span className="sk" style={{ height: 260 }} />
      </section>
      <div className="cols">
        {[0, 1].map((i) => (
          <section key={i} className="block">
            <span className="sk" style={{ width: 120, height: 20, marginBottom: 16 }} />
            {[0, 1, 2, 3, 4].map((j) => (
              <span key={j} className="sk" style={{ height: 28, marginTop: 8, width: `${90 - j * 14}%` }} />
            ))}
          </section>
        ))}
      </div>
    </div>
  )
}

const Arrow = ({ up }: { up: boolean }) => (
  <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
    <path
      d={up ? "M6 10V2M2.5 5.5 6 2l3.5 3.5" : "M6 2v8M2.5 6.5 6 10l3.5-3.5"}
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
)

function Kpi({ label, now, prev, format = short }: { label: string; now: number; prev: number; format?: (n: number) => string }) {
  const d = delta(now, prev)
  return (
    <div className="kpi">
      <dt>{label}</dt>
      <dd className="kpi-value">{format(now)}</dd>
      <dd className="kpi-delta">
        {d === null ? (
          <span>No previous data</span>
        ) : (
          <>
            <span className={d > 0 ? "pos" : d < 0 ? "neg" : undefined}>
              {d !== 0 && <Arrow up={d > 0} />}
              <span className="sr-only">{d > 0 ? "Up" : d < 0 ? "Down" : "Unchanged"}</span>
              <span>{`${Math.abs(d)}%`}</span>
            </span>
            <span className="from">from {format(prev)}</span>
          </>
        )}
      </dd>
    </div>
  )
}

function List({ title, col, unit, rows, blank = "(none)" }: { title: string; col: string; unit: string; rows: Row[]; blank?: string }) {
  const total = rows.reduce((s, r) => s + r.count, 0)
  const max = Math.max(1, ...rows.map((r) => r.count))
  return (
    <section className="block">
      <h2 className="block-title">{title}</h2>
      {rows.length === 0 ? (
        <p className="none">No data in this range</p>
      ) : (
        <table className="rank">
          <thead>
            <tr>
              <th scope="col">{col}</th>
              <th scope="col" className="num">
                {unit}
              </th>
              <th scope="col" className="num pct">
                Share
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.slice(0, 10).map((r) => (
              <tr key={r.key}>
                <td className="key">
                  <span className="share-bar" style={{ width: `${(r.count / max) * 100}%` }} />
                  <span className={r.key ? "key-text" : "key-text blank"} title={r.key || blank}>
                    {r.key || blank}
                  </span>
                </td>
                <td className="num">{count(r.count)}</td>
                <td className="num pct">{share(r.count, total)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  )
}
