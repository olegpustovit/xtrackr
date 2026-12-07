export class Unauthorized extends Error {}

export type Row = { key: string; count: number }
export type Day = { day: string; pageviews: number; visitors: number; sessions: number; conversions: number }
export type Report = {
  totals: { pageviews: number; visitors: number; sessions: number; conversions: number; revenue_cents: number }
  days: Day[]
  pages: Row[]
  referrers: Row[]
  utm_sources: Row[]
  events: Row[]
}

export async function api<T>(path: string, body?: unknown): Promise<T> {
  const res = await fetch(
    path,
    body === undefined
      ? undefined
      : { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) },
  )
  if (res.status === 401) throw new Unauthorized()
  if (!res.ok) throw new Error(`Request failed (${res.status})`)
  return (res.status === 204 ? undefined : await res.json()) as T
}
