import { useEffect, useState } from "react"
import { api, type Member, type Workspace } from "./api"
import type { Ctx } from "./App"
import { href, navigate, onLink } from "./route"

export const SNIPPET =
  "<script>window.xt=window.xt||function(){(xt.q=xt.q||[]).push(arguments)};xt('init',{endpoint:'/x'})</script><script async src=\"/x/x.js\"></script>"

// Busy and error state around one async form action.
function useAction(ctx: Ctx) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  async function run(fn: () => Promise<unknown>) {
    setBusy(true)
    setError("")
    try {
      await fn()
      return true
    } catch (e) {
      setError(ctx.fail(e))
      return false
    } finally {
      setBusy(false)
    }
  }
  return { busy, error, run }
}

const fields = (e: React.FormEvent<HTMLFormElement>) => {
  e.preventDefault()
  const form = e.currentTarget
  return [Object.fromEntries(new FormData(form)) as Record<string, string>, form] as const
}

const Err = ({ text }: { text: string }) =>
  text ? (
    <p className="error" role="alert">
      {text}
    </p>
  ) : null

export function Settings({ ctx, ws }: { ctx: Ctx; ws: Workspace | undefined }) {
  const owner = ws?.role === "owner"
  return (
    <>
      <header className="bar">
        <div>
          <h1>Settings</h1>
          <span className="muted">{ws ? ws.name : "No workspace"}</span>
        </div>
      </header>
      <div className="grid">
        <Workspaces ctx={ctx} current={ws} />
        <Account ctx={ctx} />
        {ws && owner && <Sites ctx={ctx} ws={ws} />}
        {ws && <Members ctx={ctx} ws={ws} />}
        {ws && owner && <Webhook ctx={ctx} ws={ws} />}
      </div>
    </>
  )
}

function Workspaces({ ctx, current }: { ctx: Ctx; current: Workspace | undefined }) {
  const a = useAction(ctx)
  const create = (e: React.FormEvent<HTMLFormElement>) => {
    const [f, form] = fields(e)
    a.run(async () => {
      const w = await api<Workspace>("/api/workspaces", "POST", { name: f.name })
      await ctx.reload()
      form.reset()
      navigate(href("settings", { w: w.id }))
    })
  }
  return (
    <section className="p span6">
      <h2 className="cap">Workspaces</h2>
      <ul className="rows">
        {ctx.me.workspaces.map((w) => (
          <li key={w.id}>
            <a href={href("settings", { w: w.id })} onClick={onLink} aria-current={w.id === current?.id ? "true" : undefined}>
              {w.name}
            </a>
            <span className="muted">
              {w.sites.length} {w.sites.length === 1 ? "site" : "sites"}
            </span>
            <span className="tag">{w.role}</span>
          </li>
        ))}
      </ul>
      <form className="inline" onSubmit={create}>
        <input name="name" placeholder="New workspace name" aria-label="New workspace name" required />
        <button type="submit" disabled={a.busy}>
          Create
        </button>
      </form>
      <Err text={a.error} />
    </section>
  )
}

export function AddSite({ ctx, ws, onAdded }: { ctx: Ctx; ws: Workspace; onAdded?: (host: string) => void }) {
  const a = useAction(ctx)
  const add = (e: React.FormEvent<HTMLFormElement>) => {
    const [f, form] = fields(e)
    a.run(async () => {
      const s = await api<{ host: string }>(`/api/workspaces/${ws.id}/sites`, "POST", { host: f.host.trim() })
      await ctx.reload()
      form.reset()
      onAdded?.(s.host)
    })
  }
  return (
    <>
      <form className="inline" onSubmit={add}>
        <input name="host" placeholder="example.com" aria-label="Site hostname" required />
        <button type="submit" className="primary" disabled={a.busy}>
          Add site
        </button>
      </form>
      <Err text={a.error} />
    </>
  )
}

function Sites({ ctx, ws }: { ctx: Ctx; ws: Workspace }) {
  const a = useAction(ctx)
  const remove = (host: string) =>
    confirm(`Remove ${host}? Stored events stay.`) &&
    a.run(async () => {
      await api(`/api/workspaces/${ws.id}/sites/${encodeURIComponent(host)}`, "DELETE")
      await ctx.reload()
    })
  return (
    <section className="p span12">
      <h2 className="cap">Sites</h2>
      {ws.sites.length === 0 && <p className="muted">No sites yet.</p>}
      <ul className="rows">
        {ws.sites.map((s) => (
          <li key={s}>
            <details className="site">
              <summary>
                <span>{s}</span>
                <span className="muted">Install snippet</span>
              </summary>
              <Snippet />
            </details>
            <button type="button" className="link danger" onClick={() => remove(s)} disabled={a.busy}>
              Remove
            </button>
          </li>
        ))}
      </ul>
      <Err text={a.error} />
      <AddSite ctx={ctx} ws={ws} />
    </section>
  )
}

function Snippet() {
  return (
    <div className="snippet">
      <div className="code">
        <code>{SNIPPET}</code>
        <Copy text={SNIPPET} />
      </div>
      <p className="muted">
        Paste it into every page. Your site must proxy <code>/x</code> to this xtrackr server so events stay first-party.
      </p>
    </div>
  )
}

function Copy({ text }: { text: string }) {
  const [done, setDone] = useState(false)
  const copy = () =>
    navigator.clipboard.writeText(text).then(() => {
      setDone(true)
      setTimeout(() => setDone(false), 1500)
    })
  return (
    <button type="button" onClick={copy}>
      {done ? "Copied" : "Copy"}
    </button>
  )
}

function Members({ ctx, ws }: { ctx: Ctx; ws: Workspace }) {
  const [members, setMembers] = useState<Member[] | null>(null)
  const [version, setVersion] = useState(0)
  const [loadError, setLoadError] = useState("")
  const a = useAction(ctx)
  const owner = ws.role === "owner"
  const me = ctx.me.user.id
  const base = `/api/workspaces/${ws.id}/members`

  useEffect(() => {
    let live = true
    api<Member[]>(base).then(
      (m) => live && setMembers(m),
      (e) => live && setLoadError(ctx.fail(e)),
    )
    return () => {
      live = false
    }
  }, [base, version])

  const add = (e: React.FormEvent<HTMLFormElement>) => {
    const [f, form] = fields(e)
    a.run(async () => {
      await api(base, "POST", { username: f.username.trim(), role: f.role })
      form.reset()
      setVersion((v) => v + 1)
    })
  }
  const remove = (m: Member) =>
    confirm(m.user_id === me ? `Leave ${ws.name}?` : `Remove ${m.username} from ${ws.name}?`) &&
    a.run(async () => {
      await api(`${base}/${m.user_id}`, "DELETE")
      if (m.user_id === me) await ctx.reload()
      else setVersion((v) => v + 1)
    })

  return (
    <section className="p span6">
      <h2 className="cap">Members</h2>
      <ul className="rows">
        {members?.map((m) => (
          <li key={m.user_id}>
            <span>
              {m.username}
              {m.user_id === me && <span className="muted"> (you)</span>}
            </span>
            <span className="tag">{m.role}</span>
            {(owner || m.user_id === me) && (
              <button type="button" className="link danger" onClick={() => remove(m)} disabled={a.busy}>
                {m.user_id === me ? "Leave" : "Remove"}
              </button>
            )}
          </li>
        ))}
      </ul>
      {owner && (
        <form className="inline" onSubmit={add}>
          <input name="username" placeholder="Username" aria-label="Username to add" required />
          <select name="role" aria-label="Role" defaultValue="member">
            <option value="member">member</option>
            <option value="owner">owner</option>
          </select>
          <button type="submit" disabled={a.busy}>
            Add
          </button>
        </form>
      )}
      <Err text={loadError || a.error} />
    </section>
  )
}

function Webhook({ ctx, ws }: { ctx: Ctx; ws: Workspace }) {
  const [token, setToken] = useState<{ ws: string; token: string } | null>(null)
  const a = useAction(ctx)
  const rotate = () =>
    (!ws.webhook || confirm("Rotate the token? The current one stops working.")) &&
    a.run(async () => {
      const r = await api<{ token: string }>(`/api/workspaces/${ws.id}/webhook`, "POST")
      setToken({ ws: ws.id, token: r.token })
      await ctx.reload()
    })
  const shown = token?.ws === ws.id ? token.token : null
  return (
    <section className="p span6">
      <h2 className="cap">Order webhook</h2>
      <p className="muted">
        <code>POST /webhook/order</code> with <code>Authorization: Bearer &lt;token&gt;</code>.{" "}
        {ws.webhook ? "A token is set." : "No token yet."}
      </p>
      {shown && (
        <div className="snippet">
          <div className="code">
            <code>{shown}</code>
            <Copy text={shown} />
          </div>
          <p className="muted">Shown once. Store it now.</p>
        </div>
      )}
      <div className="actions">
        <button type="button" onClick={rotate} disabled={a.busy}>
          {ws.webhook ? "Rotate token" : "Create token"}
        </button>
      </div>
      <Err text={a.error} />
    </section>
  )
}

function Account({ ctx }: { ctx: Ctx }) {
  const { me, config } = ctx
  const pw = useAction(ctx)
  const oidc = useAction(ctx)
  const [saved, setSaved] = useState(false)
  const change = (e: React.FormEvent<HTMLFormElement>) => {
    const [f, form] = fields(e)
    setSaved(false)
    pw.run(async () => {
      await api("/api/me/password", "POST", { current: me.user.has_password ? f.current : null, new: f.new })
      form.reset()
      setSaved(true)
      await ctx.reload()
    })
  }
  const unlink = () =>
    oidc.run(async () => {
      await api("/api/me/oidc", "DELETE")
      await ctx.reload()
    })
  return (
    <section className="p span6">
      <h2 className="cap">Your account</h2>
      <p>
        Signed in as <b>{me.user.username}</b>
      </p>
      <form className="stack" onSubmit={change}>
        {me.user.has_password && (
          <label className="field">
            <span className="cap">Current password</span>
            <input name="current" type="password" autoComplete="current-password" required />
          </label>
        )}
        <label className="field">
          <span className="cap">{me.user.has_password ? "New password" : "Set a password"}</span>
          <input name="new" type="password" autoComplete="new-password" required />
        </label>
        <div className="actions">
          <button type="submit" disabled={pw.busy}>
            {me.user.has_password ? "Change password" : "Set password"}
          </button>
          {saved && <span className="up">Saved</span>}
        </div>
      </form>
      <Err text={pw.error} />
      {config.oidc && (
        <div className="oidc">
          <span>
            {config.oidc.label}: {me.oidc_linked ? <span className="up">linked</span> : <span className="muted">not linked</span>}
          </span>
          {me.oidc_linked ? (
            <button
              type="button"
              className="link danger"
              onClick={unlink}
              disabled={oidc.busy || !me.user.has_password}
              title={me.user.has_password ? undefined : "Set a password first"}
            >
              Unlink
            </button>
          ) : (
            <a className="button" href={`${config.oidc.start}?link=1`}>
              Link {config.oidc.label}
            </a>
          )}
        </div>
      )}
      <Err text={oidc.error} />
    </section>
  )
}
