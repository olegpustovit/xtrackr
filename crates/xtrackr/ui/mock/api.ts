// Fixture-backed fake of the dashboard API (docs/api.md), shared by `bun run mock` and the tests.
// Sign in as dev@example.com / dev. State lives in memory and resets when the mock starts.
import config from "../fixtures/config.json"
import me from "../fixtures/me.json"
import members from "../fixtures/members.json"
import report from "../fixtures/report.json"
import { funnel, meta, rawEvents, realtime, runQuery, toCsv, type QueryBody } from "./insights"

// csv replies are text/csv; everything else is JSON.
export type Reply = { status: number; body?: unknown; csv?: string }
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Body = Record<string, any>

const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v))
// Emails compare trimmed and lower-cased, as on the server.
const email = (b: Body) => (b.email ?? "").trim().toLowerCase()
const known = ["alice@example.com", "bob@example.com", "carol@example.com", "nadia@northwind.dev"]

// insights: false answers like a server built without the insights module (404 on its endpoints).
export function createMock({ insights = true } = {}) {
  let authed = false
  const state = clone(me)
  const team: Record<string, { user_id: string; email: string; role: string }[]> = clone(members)
  const ipMode: Record<string, string> = {}
  let n = 10
  const err = (status: number, error: string): Reply => ({ status, body: { error } })
  const ok = (body?: unknown, status = body === undefined ? 204 : 200): Reply => ({ status, body })

  return function handle(method: string, url: string, body: Body = {}): Reply {
    const u = new URL(url, "http://mock")
    const path = u.pathname.replace(/^\/api/, "")
    const parts = path.split("/").filter(Boolean)
    const route = `${method} ${path}`
    if (route === "GET /config") return ok(config)
    if (route === "POST /auth/login")
      return email(body) === "dev@example.com" && body.password === "dev" ? ((authed = true), ok()) : err(401, "Wrong email or password")
    if (route === "POST /auth/signup") {
      authed = true
      state.user.email = email(body)
      state.workspaces = [{ id: "w" + n++, name: body.workspace ?? "", role: "owner", sites: [], webhook: false }]
      return ok()
    }
    if (route === "POST /auth/logout") return (authed = false), ok()
    if (!authed) return err(401, "Not signed in")
    if (route === "GET /me") return ok(state)
    if (route === "POST /me/password") {
      if (state.user.has_password && body.current !== "dev") return err(400, "Current password is wrong")
      state.user.has_password = true
      return ok()
    }
    if (route === "DELETE /me/oidc") return (state.oidc_linked = false), ok()
    if (route === "POST /workspaces") {
      const w = { id: "w" + n++, name: body.name ?? "", role: "owner", sites: [] as string[], webhook: false }
      state.workspaces.push(w)
      team[w.id] = [{ user_id: state.user.id, email: state.user.email, role: "owner" }]
      return ok(w, 201)
    }
    if (route === "GET /report") return ok(fakeReport(u.searchParams))
    const mine = (site: string | null) => state.workspaces.some((w) => w.sites.includes(site ?? ""))
    if (!insights && (parts[0] === "insights" || parts[2] === "insights")) return err(404, "Not found")
    if (parts[0] === "insights") {
      const q = u.searchParams
      const site = method === "GET" ? q.get("site") : body.site
      if (parts[1] !== "meta" && !mine(site)) return err(404, "Unknown site")
      switch (route) {
        case "GET /insights/meta":
          return ok(meta(true))
        case "POST /insights/query":
        case "POST /insights/query.csv": {
          const b = body as QueryBody
          if (!b.metrics?.length) return err(400, "Pick at least one metric")
          if ((b.dimensions?.length ?? 0) > 3) return err(400, "At most 3 dimensions")
          return path.endsWith(".csv") ? { status: 200, csv: toCsv(runQuery({ ...b, limit: b.limit ?? 100_000 })) } : ok(runQuery(b))
        }
        case "GET /insights/realtime":
          return ok(realtime(site))
        case "POST /insights/funnel":
          if (!(body.steps?.length >= 2 && body.steps.length <= 8)) return err(400, "A funnel needs 2 to 8 steps")
          return ok(funnel(site, body.from, body.to, body.steps, body.window ?? null))
        case "GET /insights/events": {
          const ws = state.workspaces.find((w) => w.sites.includes(site))!
          // Filters as in the dashboard URL: repeated f=dim:op:value
          const filters = q.getAll("f").flatMap((f) => {
            const m = /^([a-z_]+):([a-z_]+):(.*)$/s.exec(f)
            return m ? [{ dim: m[1], op: m[2], value: m[2] === "in" ? m[3].split(",") : m[3] }] : []
          })
          return ok(rawEvents(site, q.get("from") ?? "", q.get("to") ?? "", q.get("before"), Math.min(Number(q.get("limit") ?? 200), 5000), ipMode[ws.id] ?? "full", filters))
        }
      }
      return err(404, "Not found")
    }
    const ws = state.workspaces.find((w) => w.id === parts[1])
    if (parts[0] !== "workspaces" || !ws) return err(404, "Not found")
    const owner = ws.role === "owner"
    switch (`${method} ${parts[2]}`) {
      case "POST sites": {
        const host = body.host ?? ""
        if (!owner) return err(403, "Only owners can add sites")
        if (state.workspaces.some((w) => w.sites.includes(host))) return err(409, "That site is already registered")
        ws.sites.push(host)
        return ok({ host }, 201)
      }
      case "DELETE sites":
        ws.sites = ws.sites.filter((s) => s !== decodeURIComponent(parts[3]))
        return ok()
      case "GET members":
        return ok(team[ws.id] ?? [])
      case "POST members": {
        if (!known.includes(email(body))) return err(404, "No user has that email")
        const m = { user_id: "u" + n++, email: email(body), role: body.role ?? "member" }
        team[ws.id] = [...(team[ws.id] ?? []), m]
        return ok(m, 201)
      }
      case "DELETE members":
        team[ws.id] = (team[ws.id] ?? []).filter((m) => m.user_id !== parts[3])
        if (parts[3] === state.user.id) state.workspaces = state.workspaces.filter((w) => w !== ws)
        return ok()
      case "GET insights":
        return ok({ ip_mode: ipMode[ws.id] ?? "full" })
      case "PUT insights":
        if (!owner) return err(403, "Only owners can change this")
        if (!["full", "truncated", "off"].includes(body.ip_mode)) return err(400, "Unknown IP mode")
        ipMode[ws.id] = body.ip_mode
        return ok({ ip_mode: body.ip_mode })
      case "POST webhook":
        ws.webhook = true
        return ok({ token: "xtw_" + Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2) })
    }
    return err(404, "Not found")
  }
}

// The fixture's days replayed onto the requested range; shop.example.org has no data yet.
function fakeReport(q: URLSearchParams) {
  const from = Date.parse(q.get("from") ?? ""),
    to = Date.parse(q.get("to") ?? "")
  const zero = { pageviews: 0, visitors: 0, sessions: 0, conversions: 0, revenue_cents: 0 }
  if (q.get("site") === "shop.example.org")
    return { totals: zero, previous: zero, days: [], hours: [], pages: [], referrers: [], utm_sources: [], events: [] }
  const days: (typeof report.days)[number][] = []
  for (let t = from, i = 0; t < to; t += 86_400_000, i++) {
    const src = report.days[(report.days.length * 9 + i - Math.round((to - from) / 86_400_000)) % report.days.length]
    days.push({ ...src, day: new Date(t).toISOString().slice(0, 10) })
  }
  const sum = (k: "pageviews" | "visitors" | "sessions" | "conversions") => days.reduce((s, d) => s + d[k], 0)
  const totals = {
    pageviews: sum("pageviews"),
    visitors: sum("visitors"),
    sessions: sum("sessions"),
    conversions: sum("conversions"),
    revenue_cents: sum("conversions") * 4250,
  }
  const f = [0.89, 1.08, 0.95, 0.8, 0.93]
  const previous = Object.fromEntries(Object.entries(totals).map(([k, v], i) => [k, Math.round(v * f[i])]))
  return { ...report, totals, previous, days }
}
