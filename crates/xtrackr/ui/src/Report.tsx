import { useEffect, useState } from "react"
import { api, type Report as Data, type Row, type Workspace } from "./api"
import type { Ctx } from "./App"
import { Chart, Heatmap } from "./Chart"
import { AddSite } from "./Settings"
import { navigate, onLink } from "./route"
import { count, dayLabel, delta, fillDays, money, presets, range as dates, short } from "./report"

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

  if (!ws) return <Empty title="No workspace yet" text="Create a workspace in settings to start tracking a site." />
  if (!site)
    return (
      <Empty title={`${ws.name} has no sites yet`} text="Add the hostname you want to track. You get the install snippet next.">
        {ws.role === "owner" ? (
          <AddSite ctx={ctx} ws={ws} onAdded={(host) => navigate(link("settings", { site: host }))} />
        ) : (
          <p className="muted">Ask a workspace owner to add one.</p>
        )}
      </Empty>
    )

  const r = data?.report
  const filled = r ? fillDays(r.days, from, to) : []
  return (
    <>
      <header className="bar">
        <div>
          <h1>{site}</h1>
          <span className="muted">
            {dayLabel(from)} – {dayLabel(filled.at(-1)?.day ?? from)} · UTC
          </span>
        </div>
        <div className="seg" role="group" aria-label="Date range">
          {presets.map((p) => (
            <a key={p.key} href={link("", { range: p.key === "30d" ? undefined : p.key })} onClick={onLink} aria-pressed={p.key === range}>
              {p.label}
            </a>
          ))}
        </div>
      </header>
      {error && <p className="banner" role="alert">{error}</p>}
      {r && (
        <div className={data.key === key ? "grid" : "grid stale"}>
          <section className="kpis span12" aria-label="Totals">
            <Kpi label="Pageviews" now={r.totals.pageviews} prev={r.previous.pageviews} />
            <Kpi label="Visitors" now={r.totals.visitors} prev={r.previous.visitors} />
            <Kpi label="Sessions" now={r.totals.sessions} prev={r.previous.sessions} />
            <Kpi label="Conversions" now={r.totals.conversions} prev={r.previous.conversions} />
            <Kpi label="Revenue" now={r.totals.revenue_cents} prev={r.previous.revenue_cents} format={money} />
          </section>
          <section className="p span12">
            <Chart days={filled} />
          </section>
          <section className="p span6">
            <Heatmap hours={r.hours} />
          </section>
          <List title="Top pages" rows={r.pages} />
          <List title="Referrers" rows={r.referrers} empty="(direct)" span="span4" />
          <List title="UTM sources" rows={r.utm_sources} span="span4" />
          <List title="Events" rows={r.events} span="span4" />
        </div>
      )}
    </>
  )
}

function Empty({ title, text, children }: { title: string; text: string; children?: React.ReactNode }) {
  return (
    <section className="empty">
      <span className="cap">Get started</span>
      <h1>{title}</h1>
      <p className="muted">{text}</p>
      {children}
    </section>
  )
}

function Kpi({ label, now, prev, format = short }: { label: string; now: number; prev: number; format?: (n: number) => string }) {
  const d = delta(now, prev)
  return (
    <div className="kpi">
      <span className="cap">{label}</span>
      <div className="kpi-row">
        <strong className="big">{format(now)}</strong>
        {d !== null && (
          <span className={d > 0 ? "up" : d < 0 ? "down" : "muted"} title={`Previous period: ${format(prev)}`}>
            {`${d > 0 ? "+" : ""}${d}%`}
          </span>
        )}
      </div>
    </div>
  )
}

function List({ title, rows, empty = "(none)", span = "span6" }: { title: string; rows: Row[]; empty?: string; span?: string }) {
  const total = rows.reduce((s, r) => s + r.count, 0)
  return (
    <section className={`p ${span}`}>
      <h2 className="cap">{title}</h2>
      {rows.length === 0 ? (
        <p className="muted">No data in this range</p>
      ) : (
        <ol className="rank">
          {rows.slice(0, 10).map((r, i) => {
            const share = total ? (r.count / total) * 100 : 0
            return (
              <li key={r.key}>
                <span className="i">{i + 1}</span>
                <span className="k" title={r.key || empty}>
                  {r.key || empty}
                </span>
                <span className="n">{count(r.count)}</span>
                <span className="s">{Math.round(share)}%</span>
                <i style={{ width: `calc((100% - 28px) * ${share / 100})` }} />
              </li>
            )
          })}
        </ol>
      )}
    </section>
  )
}
