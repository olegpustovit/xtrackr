import { useEffect, useRef, useState } from "react"
import { api, ApiError, message, type Config, type Me } from "./api"
import { href, navigate, onLink, useRoute } from "./route"
import { presets } from "./report"
import { Report } from "./Report"
import { Settings } from "./Settings"
import { SignIn } from "./SignIn"
import { Chevron } from "./ui"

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

  if (error)
    return (
      <main className="wrap main">
        <p className="banner" role="alert">
          {error}
        </p>
      </main>
    )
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
  const report = page !== "settings"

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
    <>
      <header className="top">
        <div className="wrap top-main">
          <a className="brand" href={link("")} onClick={onLink}>
            xtrackr
          </a>
          <div className="switch">
            {me.workspaces.length > 0 && (
              <span className="select">
                <select aria-label="Workspace" value={ws?.id} onChange={(e) => navigate(href(page, { w: e.target.value }))}>
                  {me.workspaces.map((w) => (
                    <option key={w.id} value={w.id}>
                      {w.name}
                    </option>
                  ))}
                </select>
              </span>
            )}
            {report && ws && ws.sites.length > 0 && (
              <>
                <span className="sep" aria-hidden="true">
                  /
                </span>
                <span className="select">
                  <select aria-label="Site" value={site} onChange={(e) => navigate(link("", { site: e.target.value }))}>
                    {ws.sites.map((s) => (
                      <option key={s} value={s}>
                        {s}
                      </option>
                    ))}
                  </select>
                </span>
              </>
            )}
          </div>
          <AccountMenu email={me.user.email} settings={link("settings")} logout={logout} />
        </div>
        <div className="wrap top-sub">
          <nav className="tabs" aria-label="Main">
            <a href={link("")} onClick={onLink} aria-current={report ? "page" : undefined}>
              Report
            </a>
            <a href={link("settings")} onClick={onLink} aria-current={report ? undefined : "page"}>
              Settings
            </a>
          </nav>
          {report && site && (
            <nav className="seg" aria-label="Date range">
              {presets.map((p) => (
                <a
                  key={p.key}
                  href={link("", { range: p.key === "30d" ? undefined : p.key })}
                  onClick={onLink}
                  aria-current={p.key === range ? "true" : undefined}
                  aria-label={p.label}
                >
                  <span className="long" aria-hidden="true">
                    {p.label}
                  </span>
                  <span className="short" aria-hidden="true">
                    {p.short}
                  </span>
                </a>
              ))}
            </nav>
          )}
        </div>
      </header>
      <main className="wrap main">
        {callbackError && (
          <p className="banner" role="alert">
            {oidcError(callbackError, config)}
          </p>
        )}
        {report ? (
          <Report ctx={ctx} ws={ws} site={site} range={range} link={link} />
        ) : (
          <Settings ctx={ctx} ws={ws} install={params.get("install")} />
        )}
      </main>
    </>
  )
}

// Account button with a light-dismiss popover menu, placed under the button.
function AccountMenu({ email, settings, logout }: { email: string; settings: string; logout: () => void }) {
  const button = useRef<HTMLButtonElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  const place = (e: React.ToggleEvent<HTMLDivElement>) => {
    const b = button.current
    if (e.newState !== "open" || !b) return
    const r = b.getBoundingClientRect()
    e.currentTarget.style.top = `${r.bottom + scrollY + 6}px`
    e.currentTarget.style.right = `${document.documentElement.clientWidth - r.right}px`
  }
  const close = () => menu.current?.hidePopover?.()
  return (
    <>
      <button ref={button} type="button" className="ghost account" popoverTarget="account-menu">
        <span className="account-name">{email}</span>
        <Chevron />
      </button>
      <div ref={menu} id="account-menu" className="menu" popover="auto" onBeforeToggle={place}>
        <p className="menu-head">
          <span>Signed in as</span>
          {email}
        </p>
        <hr />
        <a
          href={settings}
          onClick={(e) => {
            close()
            onLink(e)
          }}
        >
          Account settings
        </a>
        <button
          type="button"
          onClick={() => {
            close()
            logout()
          }}
        >
          Sign out
        </button>
      </div>
    </>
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
