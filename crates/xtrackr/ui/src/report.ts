import type { Day } from "./api"

const iso = (d: Date) => d.toISOString().slice(0, 10)

// UTC dates; `to` is exclusive (tomorrow), so the range ends with today.
export function range(days: number, now = new Date()) {
  const to = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() + 1))
  const from = new Date(to.getTime() - days * 86_400_000)
  return { from: iso(from), to: iso(to) }
}

// One entry per day in [from, to), zeros where the report has no row.
export function fillDays(days: Day[], from: string, to: string): Day[] {
  const byDay = new Map(days.map((d) => [d.day, d]))
  const out: Day[] = []
  for (let t = Date.parse(from); t < Date.parse(to); t += 86_400_000) {
    const day = iso(new Date(t))
    out.push(byDay.get(day) ?? { day, pageviews: 0, visitors: 0, sessions: 0, conversions: 0 })
  }
  return out
}

export const count = (n: number) => n.toLocaleString("en-US")

// Totals mix currencies, so revenue is shown as a plain amount in major units.
export const money = (cents: number) =>
  (cents / 100).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })
