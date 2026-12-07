// Formatting for numbers, dates and query columns. Intl formatters are created once.
export type ColType = "string" | "int" | "float" | "percent" | "duration" | "money" | "time" | "country" | "weekday" | "hour"

const int = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 })
const dec = new Intl.NumberFormat("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })
const pct1 = new Intl.NumberFormat("en-US", { style: "percent", minimumFractionDigits: 1, maximumFractionDigits: 1 })
const compact = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 })
const regions = new Intl.DisplayNames(["en"], { type: "region" })
const dayFmt = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", timeZone: "UTC" })
const dayLong = new Intl.DateTimeFormat("en-US", { weekday: "short", month: "short", day: "numeric", year: "numeric", timeZone: "UTC" })
const timeFmt = new Intl.DateTimeFormat("en-GB", { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit", timeZone: "UTC", hour12: false })

export const count = (n: number) => int.format(n)
export const decimal = (n: number) => dec.format(n)
export const percent = (fraction: number) => pct1.format(fraction)
export const short = (n: number) => (Math.abs(n) < 10_000 ? int.format(n) : compact.format(n))
export const money = (cents: number) => dec.format(cents / 100)
export function duration(s: number) {
  s = Math.round(s)
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60
  return h ? `${h}h ${String(m).padStart(2, "0")}m` : `${m}m ${String(r).padStart(2, "0")}s`
}
export function country(code: string) {
  if (!code) return "Unknown"
  try {
    return regions.of(code) ?? code
  } catch {
    return code
  }
}
// "2026-12-07T00:00:00Z" or "2026-12-07" -> "Dec 7"
export const day = (t: string) => dayFmt.format(new Date(t.length === 10 ? t + "T00:00:00Z" : t))
export const longDay = (t: string) => dayLong.format(new Date(t.length === 10 ? t + "T00:00:00Z" : t))
// ISO timestamp -> "2026-12-07 14:03:11" (UTC)
export const stamp = (t: string) => timeFmt.format(new Date(t)).replace(",", "").replace(/(\d+)\/(\d+)\/(\d+)/, "$3-$2-$1")
const weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]

export const isNumeric = (t?: ColType) => t === "int" || t === "float" || t === "percent" || t === "duration" || t === "money" || t === "hour"

// Display text for one cell. Empty strings read as "(none)" so direct traffic and unset UTMs stay visible.
export function cellText(t: ColType | undefined, v: unknown): string {
  if (v == null) return isNumeric(t) || t === "time" ? "" : "(none)"
  switch (t) {
    case "int": return int.format(Number(v))
    case "float": return dec.format(Number(v))
    case "percent": return pct1.format(Number(v))
    case "duration": return duration(Number(v))
    case "money": return money(Number(v))
    case "time": return String(v).endsWith("T00:00:00Z") ? String(v).slice(0, 10) : stamp(String(v))
    case "country": return v ? `${v}  ${country(String(v))}` : "(none)"
    case "weekday": return weekdays[Number(v) - 1] ?? String(v)
    case "hour": return String(v).padStart(2, "0") + ":00"
  }
  return v === "" ? "(none)" : String(v)
}

// Column type for a query column, from its name (types in the API are storage types).
export function colType(name: string, apiType?: string): ColType {
  switch (name) {
    case "bounce_rate": return "percent"
    case "avg_session_seconds": return "duration"
    case "revenue_cents": return "money"
    case "pages_per_session": return "float"
    case "time": return "time"
    case "country": return "country"
    case "weekday": return "weekday"
    case "hour": return "hour"
  }
  return apiType === "int" ? "int" : apiType === "float" ? "float" : apiType === "time" ? "time" : "string"
}

export const METRIC_LABELS: Record<string, string> = {
  visitors: "Visitors",
  pageviews: "Pageviews",
  sessions: "Sessions",
  events: "Events",
  bounce_rate: "Bounce rate",
  avg_session_seconds: "Avg. session",
  pages_per_session: "Pages / session",
  conversions: "Conversions",
  revenue_cents: "Revenue",
}
export const DIM_LABELS: Record<string, string> = {
  time: "Time",
  page: "Page",
  entry_page: "Entry page",
  exit_page: "Exit page",
  referrer: "Referrer",
  utm_source: "UTM source",
  utm_medium: "UTM medium",
  utm_campaign: "UTM campaign",
  utm_term: "UTM term",
  utm_content: "UTM content",
  country: "Country",
  region: "Region",
  city: "City",
  os: "OS",
  device: "Device",
  browser: "Browser",
  browser_version: "Browser version",
  screen: "Screen",
  language: "Language",
  event: "Event",
  hour: "Hour (UTC)",
  weekday: "Weekday",
  ip: "IP address",
}
export const OP_LABELS: Record<string, string> = {
  eq: "is",
  neq: "is not",
  contains: "contains",
  not_contains: "excludes",
  in: "any of",
  gt: ">",
  lt: "<",
}
export const label = (name: string) => METRIC_LABELS[name] ?? DIM_LABELS[name] ?? name

// Value of one metric formatted for a KPI or tooltip.
export const metricText = (name: string, v: number) => cellText(colType(name, "int"), v)

// Relative change; null when there is nothing to compare.
export function delta(now: number, prev: number) {
  if (!prev) return null
  return (now - prev) / prev
}
