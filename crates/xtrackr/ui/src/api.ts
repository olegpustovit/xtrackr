export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message)
  }
}

export type Config = { signup: boolean; oidc: null | { label: string; start: string } }
export type Role = "owner" | "member"
export type Workspace = { id: string; name: string; role: Role; sites: string[]; webhook: boolean }
export type Me = {
  user: { id: string; username: string; has_password: boolean }
  oidc_linked: boolean
  workspaces: Workspace[]
}
export type Member = { user_id: string; username: string; role: Role }

export type Row = { key: string; count: number }
export type Day = { day: string; pageviews: number; visitors: number; sessions: number; conversions: number }
export type Totals = { pageviews: number; visitors: number; sessions: number; conversions: number; revenue_cents: number }
export type Report = {
  totals: Totals
  previous: Totals
  days: Day[]
  hours: number[][]
  pages: Row[]
  referrers: Row[]
  utm_sources: Row[]
  events: Row[]
}

// Same-origin JSON call. Errors carry the server's {"error"} sentence when there is one.
export async function api<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  const res = await fetch(
    path,
    method === "GET"
      ? undefined
      : { method, headers: { "Content-Type": "application/json" }, body: JSON.stringify(body ?? {}) },
  )
  if (!res.ok) {
    const err = (await res.json().catch(() => null)) as { error?: string } | null
    throw new ApiError(res.status, err?.error ?? `Request failed (${res.status})`)
  }
  return (res.status === 204 ? undefined : await res.json()) as T
}

export const message = (e: unknown) => (e instanceof Error ? e.message : String(e))
