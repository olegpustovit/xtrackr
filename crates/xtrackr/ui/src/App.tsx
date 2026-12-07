import { useEffect, useState } from "react"
import { api, ApiError, message, type Config, type Me, type Workspace } from "./api"
import { Events } from "./Events"
import { Explore } from "./Explore"
import { FilterBar } from "./Filters"
import { Funnels } from "./Funnels"
import { Overview } from "./Overview"
import { Palette, type Command } from "./Palette"
import { Realtime } from "./Realtime"
import { BASE, href, navigate, onLink, useRoute } from "./route"
import { Settings } from "./Settings"
import { SignIn } from "./SignIn"
import { clearCache, filtersOf, PRESETS, rangeOf, readable, setParams, type Range } from "./state"
import { DIM_LABELS } from "./fmt"

type Session = { config: Config; me: Me | null }

export function App() {
  const [session, setSession] = useState<Session | null>(null)
  const [error, setError] = useState("")

  // Loads the public config and the signed-in user; a 401 means signed out.
  async function load() {
    try {
      const config = await api<Config>("/api/config")
      const me = await api<Me>("/api/me").catch((e) => {
        if (e instanceof ApiError && e.status === 401) return null
        throw e
      })
      if (!me) clearCache()
      setSession({ config, me })
      setError("")
    } catch (e) {
      setError(message(e))
    }
  }

  useEffect(() => {
    load()
    const out = () => load()
    addEventListener("xt:signedout", out)
    return () => removeEventListener("xt:signedout", out)
  }, [])

  if (error)
    return (
      <p className="banner fatal" role="alert">
        {error}
      </p>
    )
  if (!session) return null
  if (!session.me) return <SignIn config={session.config} onDone={load} />
  return <Shell config={session.config} me={session.me} reload={load} />
}

export type Ctx = { config: Config; me: Me; reload: () => Promise<void>; fail: (e: unknown) => string }
// What every view gets: the selected workspace and site, the date range and the global filters.
export type View = { ctx: Ctx; ws: Workspace | undefined; site: string | undefined; range: Range; params: URLSearchParams }

export const VIEWS = [
  { page: "", label: "Overview", key: "o" },
  { page: "explore", label: "Explore", key: "x" },
  { page: "realtime", label: "Realtime", key: "r" },
  { page: "funnels", label: "Funnels", key: "f" },
  { page: "events", label: "Events", key: "e" },
  { page: "settings", label: "Settings", key: "s" },
] as const

// Views that need the insights module on the server.
const INSIGHTS_ONLY: string[] = ["realtime", "funnels", "events"]

// Params that follow the user from view to view.
const GLOBAL = ["w", "site", "range", "from", "to", "f"]
export function viewHref(page: string, extra: Record<string, string> = {}) {
  const cur = new URLSearchParams(location.search)
  const q = new URLSearchParams()
  for (const k of GLOBAL) cur.getAll(k).forEach((v) => q.append(k, v))
  for (const [k, v] of Object.entries(extra)) q.set(k, v)
  const s = readable(q.toString())
  return BASE + page + (s ? "?" + s : "")
}

const typing = (t: EventTarget | null) =>
  t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|SELECT|TEXTAREA)$/.test(t.tagName))

function Shell({ config, me, reload }: { config: Config; me: Me; reload: () => Promise<void> }) {
  const { page, params } = useRoute()
  const [palette, setPalette] = useState(false)
  // false when the server was built without insights: its views are hidden.
  const [insights, setInsights] = useState(true)
  useEffect(() => {
    api("/api/insights/meta").catch((e) => e instanceof ApiError && e.status === 404 && setInsights(false))
  }, [])
  const views = VIEWS.filter((v) => insights || !INSIGHTS_ONLY.includes(v.page))
  const ws = me.workspaces.find((w) => w.id === params.get("w")) ?? me.workspaces[0]
  const site = ws?.sites.find((s) => s === params.get("site")) ?? ws?.sites[0]
  const range = rangeOf(params)
  const callbackError = params.get("error")
  const fail = (e: unknown) => {
    if (e instanceof ApiError && e.status === 401) reload()
    return message(e)
  }
  const ctx: Ctx = { config, me, reload, fail }
  const view: View = { ctx, ws, site, range, params }
  const logout = () => api("/api/auth/logout", "POST").then(() => navigate(href("", {})), fail).then(reload)
  const current = VIEWS.find((v) => v.page === page) ?? VIEWS[0]
  const unavailable = !insights && INSIGHTS_ONLY.includes(current.page)

  // Single-key view shortcuts and Cmd/Ctrl+K, never while typing.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault()
        setPalette((p) => !p)
        return
      }
      if (e.metaKey || e.ctrlKey || e.altKey || typing(e.target) || document.querySelector("dialog[open]")) return
      const v = views.find((v) => v.key === e.key)
      if (v) {
        e.preventDefault()
        navigate(viewHref(v.page))
      }
    }
    addEventListener("keydown", onKey)
    return () => removeEventListener("keydown", onKey)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [insights])

  const commands: Command[] = [
    ...views.map((v) => ({ group: "Go to", label: v.label, hint: v.key.toUpperCase(), run: () => navigate(viewHref(v.page)) })),
    ...PRESETS.map((p) => ({ group: "Range", label: p.key === "today" ? "Today" : `Last ${p.label}`, run: () => setParams({ range: p.key === "30d" ? undefined : p.key, from: undefined, to: undefined }) })),
    ...me.workspaces.flatMap((w) => w.sites.map((s) => ({ group: "Site", label: `${s}`, hint: w.name, run: () => setParams({ w: w.id, site: s }) }))),
    ...Object.entries(DIM_LABELS)
      .filter(([k]) => k !== "time")
      .map(([k, l]) => ({ group: "Explore", label: `Break down by ${l.toLowerCase()}`, run: () => navigate(viewHref("explore", { d: k })) })),
    ...(filtersOf(params).length ? [{ group: "Filters", label: "Clear all filters", run: () => setParams({ f: undefined }) }] : []),
    { group: "Account", label: "Sign out", run: logout },
  ]

  return (
    <div className="app">
      <header className="top">
        <a className="brand" href={viewHref("")} onClick={onLink}>
          xtrackr
        </a>
        <div className="scope">
          {me.workspaces.length > 0 && (
            <select aria-label="Workspace" value={ws?.id} onChange={(e) => setParams({ w: e.target.value, site: undefined, f: undefined })}>
              {me.workspaces.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.name}
                </option>
              ))}
            </select>
          )}
          {ws && ws.sites.length > 0 && (
            <>
              <span className="sep" aria-hidden="true">
                /
              </span>
              <select aria-label="Site" value={site} onChange={(e) => setParams({ site: e.target.value, f: undefined })}>
                {ws.sites.map((s) => (
                  <option key={s} value={s}>
                    {s}
                  </option>
                ))}
              </select>
            </>
          )}
        </div>
        <RangePicker range={range} />
        <FilterBar params={params} />
        <button type="button" className="cmdk" onClick={() => setPalette(true)} aria-keyshortcuts="Control+K Meta+K">
          Commands <kbd>Ctrl K</kbd>
        </button>
      </header>
      <nav className="rail" aria-label="Views">
        {views.map((v) => (
          <a key={v.page} href={viewHref(v.page)} onClick={onLink} aria-current={v === current ? "page" : undefined} aria-keyshortcuts={v.key}>
            {v.label}
            <kbd>{v.key.toUpperCase()}</kbd>
          </a>
        ))}
        <div className="rail-foot">
          <span className="rail-user" title={me.user.email}>
            {me.user.email}
          </span>
          <button type="button" className="link" onClick={logout}>
            Sign out
          </button>
        </div>
      </nav>
      <main className="content">
        {callbackError && (
          <p className="banner" role="alert">
            {oidcError(callbackError, config)}
          </p>
        )}
        {unavailable ? (
          <section className="empty">
            <h2>{current.label} is not available</h2>
            <p className="muted">This server was built without the insights module.</p>
            <a className="text-link" href={viewHref("")} onClick={onLink}>
              Go to Overview
            </a>
          </section>
        ) : current.page === "" ? (
          <Overview {...view} />
        ) : current.page === "explore" ? (
          <Explore {...view} />
        ) : current.page === "settings" ? (
          <div className="scroll-page">
            <Settings ctx={ctx} ws={ws} install={params.get("install")} />
          </div>
        ) : current.page === "realtime" ? (
          <Realtime {...view} />
        ) : current.page === "funnels" ? (
          <Funnels {...view} />
        ) : (
          <Events {...view} />
        )}
      </main>
      {palette && <Palette commands={commands} onClose={() => setPalette(false)} />}
    </div>
  )
}

function RangePicker({ range }: { range: Range }) {
  const toIncl = new Date(Date.parse(range.to) - 86_400_000).toISOString().slice(0, 10)
  const custom = (from: string, to: string) => from && to && from <= to && setParams({ from, to, range: undefined })
  return (
    <div className="range">
      <div className="seg" role="group" aria-label="Date range">
        {PRESETS.map((p) => (
          <button
            key={p.key}
            type="button"
            aria-pressed={range.key === p.key}
            onClick={() => setParams({ range: p.key === "30d" ? undefined : p.key, from: undefined, to: undefined })}
          >
            {p.label}
          </button>
        ))}
      </div>
      <input type="date" aria-label="From" value={range.from} max={toIncl} onChange={(e) => custom(e.target.value, toIncl)} />
      <span className="sep" aria-hidden="true">
        –
      </span>
      <input type="date" aria-label="To" value={toIncl} min={range.from} onChange={(e) => custom(range.from, e.target.value)} />
    </div>
  )
}

// Plain sentences for the ?error= codes the OIDC callback redirects with.
export function oidcError(code: string, config: Config) {
  const label = config.oidc?.label ?? "the identity provider"
  switch (code) {
    case "not_linked":
      return `No xtrackr account is linked to that ${label} account, and signup is closed.`
    case "already_linked":
      return `That ${label} account is already linked to another xtrackr user.`
    case "email_unverified":
      return `Your ${label} email address is not verified yet. Verify it and try again.`
    default:
      return `Sign-in with ${label} did not complete. Please try again.`
  }
}
