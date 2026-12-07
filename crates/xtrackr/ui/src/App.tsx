import { useEffect, useState } from "react"
import { api, ApiError, message, type Config, type Me } from "./api"
import { href, navigate, onLink, useRoute } from "./route"
import { presets } from "./report"
import { Report } from "./Report"
import { Settings } from "./Settings"
import { SignIn } from "./SignIn"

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
      setSession({ config, me })
      setError("")
    } catch (e) {
      setError(message(e))
    }
  }

  useEffect(() => {
    load()
  }, [])

  if (error) return <p className="fatal" role="alert">{error}</p>
  if (!session) return null
  if (!session.me) return <SignIn config={session.config} onDone={load} />
  return <Shell config={session.config} me={session.me} reload={load} />
}

export type Ctx = { config: Config; me: Me; reload: () => Promise<void>; fail: (e: unknown) => string }

function Shell({ config, me, reload }: { config: Config; me: Me; reload: () => Promise<void> }) {
  const { page, params } = useRoute()
  const ws = me.workspaces.find((w) => w.id === params.get("w")) ?? me.workspaces[0]
  const site = ws?.sites.find((s) => s === params.get("site")) ?? ws?.sites[0]
  const range = presets.find((p) => p.key === params.get("range"))?.key ?? "30d"
  const callbackError = params.get("error")

  // A 401 anywhere means the session ended: reload to show the sign-in screen.
  const fail = (e: unknown) => {
    if (e instanceof ApiError && e.status === 401) reload()
    return message(e)
  }
  const ctx: Ctx = { config, me, reload, fail }

  const logout = () => api("/api/auth/logout", "POST").then(() => navigate(href("", {})), fail).then(reload)
  const link = (p: string, extra: Record<string, string | undefined> = {}) =>
    href(p, { w: ws?.id, site, range: range === "30d" ? undefined : range, ...extra })

  return (
    <div className="shell">
      <aside className="side">
        <a className="brand" href={link("")} onClick={onLink}>
          xtrackr
        </a>
        {me.workspaces.length > 0 && (
          <label className="field ws">
            <span className="cap">Workspace</span>
            <select value={ws?.id} onChange={(e) => navigate(href(page, { w: e.target.value }))}>
              {me.workspaces.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.name}
                </option>
              ))}
            </select>
          </label>
        )}
        {ws && ws.sites.length > 0 && (
          <nav className="sect sites" aria-label="Sites">
            <span className="cap">Sites</span>
            {ws.sites.map((s) => (
              <a key={s} href={link("", { site: s })} onClick={onLink} aria-current={page === "" && s === site ? "page" : undefined}>
                {s}
              </a>
            ))}
          </nav>
        )}
        <nav className="sect views" aria-label="Views">
          <span className="cap">View</span>
          <a href={link("")} onClick={onLink} aria-current={page === "" ? "page" : undefined}>
            Report
          </a>
          <a href={link("settings")} onClick={onLink} aria-current={page === "settings" ? "page" : undefined}>
            Settings
          </a>
        </nav>
        <div className="who">
          <span>{me.user.username}</span>
          <button type="button" className="link" onClick={logout}>
            Sign out
          </button>
        </div>
      </aside>
      <main className="main">
        {callbackError && <p className="banner" role="alert">{oidcError(callbackError, config)}</p>}
        {page === "settings" ? (
          <Settings ctx={ctx} ws={ws} />
        ) : (
          <Report ctx={ctx} ws={ws} site={site} range={range} link={link} />
        )}
      </main>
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
