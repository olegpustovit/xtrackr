import type { Day } from "./api"

const iso = (d: Date) => d.toISOString().slice(0, 10)

export const presets = [
  { key: "today", label: "Today", short: "Today", days: 1 },
  { key: "7d", label: "7 days", short: "7d", days: 7 },
  { key: "30d", label: "30 days", short: "30d", days: 30 },
  { key: "90d", label: "90 days", short: "90d", days: 90 },
] as const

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

// 12,345 stays exact; larger figures shorten to 123.4k / 1.2M.
export function short(n: number) {
  if (n < 100_000) return count(n)
  if (n < 1_000_000) return (n / 1000).toFixed(1).replace(/\.0$/, "") + "k"
  return (n / 1_000_000).toFixed(1).replace(/\.0$/, "") + "M"
}

// Totals mix currencies, so revenue is shown as a plain amount in major units.
export const money = (cents: number) =>
  (cents / 100).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })

// Rounded percent change against the previous period; null when there is nothing to compare.
export function delta(now: number, prev: number) {
  if (prev === 0) return null
  return Math.round(((now - prev) / prev) * 100)
}

// Share of a total as a whole percent; tiny non-zero shares read "<1%".
export function share(part: number, total: number) {
  const p = total ? (part / total) * 100 : 0
  return p > 0 && p < 1 ? "<1%" : `${Math.round(p)}%`
}

const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
export const weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
// "2026-12-07" -> "Dec 7"
export const dayLabel = (day: string) => `${months[Number(day.slice(5, 7)) - 1]} ${Number(day.slice(8, 10))}`
// "2026-12-07" -> "Mon, Dec 7"
export const longDay = (day: string) => `${weekdays[(new Date(day + "T00:00:00Z").getUTCDay() + 6) % 7]}, ${dayLabel(day)}`
