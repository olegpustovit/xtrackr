"use no memo" // Forms re-render rarely; skipping the compiler keeps the bundle in budget.
import { useEffect, useState } from "react"
import { api, ApiError, type Member, type Workspace } from "./api"
import type { Ctx } from "./App"
import { href, navigate, onLink } from "./route"
import { Code, Confirm, Err, Field, GeoCredit } from "./ui"

export const SNIPPET =
  "<script>window.xt=window.xt||function(){(xt.q=xt.q||[]).push(arguments)};xt('init',{endpoint:'/x'})</script>\n<script async src=\"/x/x.js\"></script>"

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

const roleName = (r: string) => (r === "owner" ? "Owner" : "Member")

function Section({ id, title, text, children }: { id: string; title: string; text?: React.ReactNode; children: React.ReactNode }) {
  return (
    <section className="setting" id={id} aria-labelledby={`${id}-title`}>
      <div className="setting-head">
        <h2 id={`${id}-title`}>{title}</h2>
        {text && <p>{text}</p>}
      </div>
      <div className="setting-body">{children}</div>
    </section>
  )
}

export function Settings({ ctx, ws, install }: { ctx: Ctx; ws: Workspace | undefined; install: string | null }) {
  const owner = ws?.role === "owner"
  return (
    <div className="settings">
      <header className="page-head">
        <h1>Settings</h1>
        <p>{ws ? `${ws.name} · ${roleName(ws.role)}` : "No workspace yet"}</p>
      </header>
      {ws && owner && <Sites ctx={ctx} ws={ws} install={install} />}
      {ws && <Members ctx={ctx} ws={ws} />}
      {ws && <Insights ctx={ctx} ws={ws} />}
      {ws && owner && <Webhook ctx={ctx} ws={ws} />}
      <Workspaces ctx={ctx} current={ws} />
      <Account ctx={ctx} />
    </div>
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
    <Section id="workspaces" title="Workspaces" text="Workspaces own sites. Switch between them from the top bar.">
      {ctx.me.workspaces.length > 0 && (
        <ul className="list">
          {ctx.me.workspaces.map((w) => (
            <li key={w.id}>
              <span className="grow">
                {w.id === current?.id ? (
                  <span className="strong">{w.name}</span>
                ) : (
                  <a className="text-link" href={href("settings", { w: w.id })} onClick={onLink}>
                    {w.name}
                  </a>
                )}
                {w.id === current?.id && <span className="muted"> (current)</span>}
              </span>
              <span className="muted">
                {w.sites.length} {w.sites.length === 1 ? "site" : "sites"}
              </span>
              <span className="role">{roleName(w.role)}</span>
            </li>
          ))}
        </ul>
      )}
      <form className="row" onSubmit={create}>
        <Field label="New workspace" error={a.error}>
          <input name="name" placeholder="Workspace name" required />
        </Field>
        <button type="submit" disabled={a.busy}>
          Create workspace
        </button>
      </form>
    </Section>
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
    <form className="row" onSubmit={add}>
      <Field label="Site hostname" error={a.error}>
        <input name="host" placeholder="example.com" spellCheck={false} autoCapitalize="off" required />
      </Field>
      <button type="submit" className="primary" disabled={a.busy}>
        Add site
      </button>
    </form>
  )
}

function Sites({ ctx, ws, install }: { ctx: Ctx; ws: Workspace; install: string | null }) {
  const a = useAction(ctx)
  const [open, setOpen] = useState<string | null>(install)
  const remove = (host: string) =>
    a.run(async () => {
      await api(`/api/workspaces/${ws.id}/sites/${encodeURIComponent(host)}`, "DELETE")
      await ctx.reload()
    })
  return (
    <Section id="sites" title="Sites" text={`Hostnames tracked in ${ws.name}. Each site needs the install snippet on its pages.`}>
      {ws.sites.length === 0 ? (
        <p className="none">No sites yet. Add the first one below.</p>
      ) : (
        <ul className="list">
          {ws.sites.map((s) => (
            <li key={s} className="wrap-row">
              <span className="grow strong">{s}</span>
              <button type="button" className="ghost small" aria-expanded={open === s} onClick={() => setOpen(open === s ? null : s)}>
                {open === s ? "Hide snippet" : "Install snippet"}
              </button>
              <Confirm label="Remove" question={`Remove ${s}? Stored events stay.`} busy={a.busy} onConfirm={() => remove(s)} />
              {open === s && (
                <div className="snippet">
                  <Code text={SNIPPET} />
                  <p className="hint">
                    Paste it into every page of {s}. The site must proxy <code>/x</code> to this xtrackr server so events stay first-party.
                  </p>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
      <Err text={a.error} />
      <AddSite ctx={ctx} ws={ws} onAdded={setOpen} />
    </Section>
  )
}

function Members({ ctx, ws }: { ctx: Ctx; ws: Workspace }) {
  const [members, setMembers] = useState<Member[] | null>(null)
  const [version, setVersion] = useState(0)
  const [loadError, setLoadError] = useState("")
  const a = useAction(ctx)
  const add = useAction(ctx)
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

  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    const [f, form] = fields(e)
    add.run(async () => {
      await api(base, "POST", { email: f.email.trim(), role: f.role })
      form.reset()
      setVersion((v) => v + 1)
    })
  }
  const remove = (m: Member) =>
    a.run(async () => {
      await api(`${base}/${m.user_id}`, "DELETE")
      if (m.user_id === me) await ctx.reload()
      else setVersion((v) => v + 1)
    })

  return (
    <Section id="members" title="Members" text={owner ? `People with access to ${ws.name}. Owners manage sites, members and the webhook.` : `People with access to ${ws.name}.`}>
      {members === null && !loadError ? (
        <span className="sk" style={{ height: 104 }} />
      ) : (
        members && (
          <ul className="list">
            {members.map((m) => (
              <li key={m.user_id} className="wrap-row">
                <span className="grow ellipsis">
                  {m.email}
                  {m.user_id === me && <span className="muted"> (you)</span>}
                </span>
                <span className="role">{roleName(m.role)}</span>
                {(owner || m.user_id === me) && (
                  <Confirm
                    label={m.user_id === me ? "Leave" : "Remove"}
                    question={m.user_id === me ? `Leave ${ws.name}?` : `Remove ${m.email}?`}
                    busy={a.busy}
                    onConfirm={() => remove(m)}
                  />
                )}
              </li>
            ))}
          </ul>
        )
      )}
      <Err text={loadError || a.error} />
      {owner && (
        <form className="row" onSubmit={submit}>
          <Field label="Email" error={add.error}>
            <input name="email" type="email" placeholder="name@company.com" autoComplete="off" spellCheck={false} required />
          </Field>
          <Field label="Role">
            <span className="select">
              <select name="role" defaultValue="member">
                <option value="member">Member</option>
                <option value="owner">Owner</option>
              </select>
            </span>
          </Field>
          <button type="submit" disabled={add.busy}>
            Add member
          </button>
        </form>
      )}
    </Section>
  )
}

const IP_MODES = [
  ["full", "Full", "Stores each visitor's full IP address. Anyone in this workspace can see it per event."],
  ["truncated", "Truncated", "Stores the address with the last part zeroed (/24 or /48), so it no longer points to one household."],
  ["off", "Off", "Stores no IP addresses. Location is still looked up when the event arrives, then the address is dropped."],
] as const

// Hidden when the server is built without the insights module (404).
function Insights({ ctx, ws }: { ctx: Ctx; ws: Workspace }) {
  const [mode, setMode] = useState<{ ws: string; saved: string; value: string } | null>(null)
  const [missing, setMissing] = useState(false)
  const [loadError, setLoadError] = useState("")
  const [saved, setSaved] = useState(false)
  const a = useAction(ctx)
  const owner = ws.role === "owner"
  const url = `/api/workspaces/${ws.id}/insights`
  useEffect(() => {
    let live = true
    setSaved(false)
    api<{ ip_mode: string }>(url).then(
      (r) => live && setMode({ ws: ws.id, saved: r.ip_mode, value: r.ip_mode }),
      (e) => live && (e instanceof ApiError && e.status === 404 ? setMissing(true) : setLoadError(ctx.fail(e))),
    )
    return () => {
      live = false
    }
  }, [url])
  if (missing) return null
  const m = mode?.ws === ws.id ? mode : null
  const save = (e: React.FormEvent) => {
    e.preventDefault()
    if (!m) return
    a.run(async () => {
      const r = await api<{ ip_mode: string }>(url, "PUT", { ip_mode: m.value })
      setMode({ ...m, saved: r.ip_mode, value: r.ip_mode })
      setSaved(true)
    })
  }
  return (
    <Section id="insights" title="Insights" text="What xtrackr keeps of visitor IP addresses. Events sent without consent never keep one.">
      {!m && !loadError ? (
        <span className="sk" style={{ height: 96 }} />
      ) : (
        m && (
          <form className="form" onSubmit={save}>
            <fieldset className="modes" disabled={!owner || a.busy}>
              <legend className="label">IP storage</legend>
              {IP_MODES.map(([v, l, t]) => (
                <label key={v} className="mode">
                  <input type="radio" name="ip_mode" value={v} checked={m.value === v} onChange={() => (setMode({ ...m, value: v }), setSaved(false))} />
                  <span className="strong">{l}</span>
                  <span className="muted">{t}</span>
                </label>
              ))}
            </fieldset>
            {owner ? (
              <div className="actions">
                <button type="submit" disabled={a.busy || m.value === m.saved}>
                  Save
                </button>
                {saved && (
                  <span className="pos" role="status">
                    Saved. Applies to new events.
                  </span>
                )}
              </div>
            ) : (
              <p className="hint">Only owners can change this.</p>
            )}
          </form>
        )
      )}
      <Err text={loadError || a.error} />
      <GeoCredit />
    </Section>
  )
}

function Webhook({ ctx, ws }: { ctx: Ctx; ws: Workspace }) {
  const [token, setToken] = useState<{ ws: string; token: string } | null>(null)
  const a = useAction(ctx)
  const rotate = () =>
    a.run(async () => {
      const r = await api<{ token: string }>(`/api/workspaces/${ws.id}/webhook`, "POST")
      setToken({ ws: ws.id, token: r.token })
      await ctx.reload()
    })
  const shown = token?.ws === ws.id ? token.token : null
  return (
    <Section
      id="webhook"
      title="Order webhook"
      text={
        <>
          Send orders to <code>POST /webhook/order</code> with <code>Authorization: Bearer &lt;token&gt;</code>.
        </>
      }
    >
      <p className="status-line">{ws.webhook ? "A token is set for this workspace." : "No token yet."}</p>
      {shown && (
        <div className="snippet">
          <Code text={shown} />
          <p className="hint">Shown once. Store it somewhere safe now.</p>
        </div>
      )}
      <div className="actions">
        {ws.webhook ? (
          <Confirm
            label="Rotate token"
            question="The current token stops working."
            action="Rotate token"
            quiet={false}
            busy={a.busy}
            onConfirm={rotate}
          />
        ) : (
          <button type="button" className="primary" onClick={rotate} disabled={a.busy}>
            Create token
          </button>
        )}
      </div>
      <Err text={a.error} />
    </Section>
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
    <Section
      id="account"
      title="Your account"
      text={
        <>
          Signed in as <span className="strong">{me.user.email}</span>.
        </>
      }
    >
      <form className="form narrow" onSubmit={change}>
        <h3>{me.user.has_password ? "Change password" : "Set a password"}</h3>
        {me.user.has_password && (
          <Field label="Current password">
            <input name="current" type="password" autoComplete="current-password" required />
          </Field>
        )}
        <Field label="New password" hint="At least 10 characters." error={pw.error}>
          <input name="new" type="password" autoComplete="new-password" minLength={10} required />
        </Field>
        <div className="actions">
          <button type="submit" disabled={pw.busy}>
            {me.user.has_password ? "Change password" : "Set password"}
          </button>
          {saved && (
            <span className="pos" role="status">
              Password saved
            </span>
          )}
        </div>
      </form>
      {config.oidc && (
        <div className="oidc">
          <div className="grow">
            <h3>{config.oidc.label}</h3>
            <p className="muted">
              {me.oidc_linked
                ? me.user.has_password
                  ? "Linked. You can sign in with it."
                  : "Linked. Set a password before you unlink it."
                : "Not linked. Link it to sign in without a password."}
            </p>
          </div>
          {me.oidc_linked ? (
            <button type="button" onClick={unlink} disabled={oidc.busy || !me.user.has_password}>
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
    </Section>
  )
}
