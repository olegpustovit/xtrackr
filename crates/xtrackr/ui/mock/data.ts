// Synthetic, deterministic event stream for the insights mock: ~120 days of sessions with geo, UA, UTM and orders.
// Generated once per site on first use; the shape mirrors the event_context columns in docs/insights.md.

export type Ev = {
  id: number
  ts: number
  name: string
  path: string
  referrer: string
  bid: string
  sid: string
  cid: string | null
  ip: string
  country: string
  region: string
  city: string
  os: string
  device: string
  browser: string
  bver: number
  sw: number
  language: string
  utm_source: string
  utm_medium: string
  utm_campaign: string
  utm_term: string
  utm_content: string
  revenue: number
  // index into Dataset.sessions
  si: number
}
// A session points at its events (contiguous in ev, oldest first).
export type Session = { first: number; last: number; pageviews: number; seconds: number }
export type Dataset = { ev: Ev[]; sessions: Session[] }

function rng(seed: number) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

type W<T> = [T, number][]
const pick = <T,>(r: () => number, items: W<T>): T => {
  let total = 0
  for (const [, w] of items) total += w
  let x = r() * total
  for (const [v, w] of items) if ((x -= w) < 0) return v
  return items[items.length - 1][0]
}

// country, weight, language, first IP octets, [city, region] list
const GEO: [string, number, string, number[], [string, string][]][] = [
  ["US", 24, "en", [23, 64, 98, 172], [["New York", "New York"], ["San Francisco", "California"], ["Austin", "Texas"], ["Seattle", "Washington"], ["Chicago", "Illinois"]]],
  ["DE", 13, "de", [46, 85, 91], [["Berlin", "Berlin"], ["Munich", "Bavaria"], ["Hamburg", "Hamburg"], ["Cologne", "North Rhine-Westphalia"]]],
  ["GB", 9, "en", [81, 86, 151], [["London", "England"], ["Manchester", "England"], ["Edinburgh", "Scotland"]]],
  ["FR", 6, "fr", [78, 90, 176], [["Paris", "Île-de-France"], ["Lyon", "Auvergne-Rhône-Alpes"]]],
  ["NL", 5, "nl", [77, 145], [["Amsterdam", "North Holland"], ["Rotterdam", "South Holland"]]],
  ["IN", 5, "en", [49, 103, 117], [["Bengaluru", "Karnataka"], ["Mumbai", "Maharashtra"], ["Pune", "Maharashtra"]]],
  ["CA", 4, "en", [24, 99, 142], [["Toronto", "Ontario"], ["Vancouver", "British Columbia"], ["Montreal", "Quebec"]]],
  ["PL", 3, "pl", [31, 83, 188], [["Warsaw", "Masovia"], ["Kraków", "Lesser Poland"]]],
  ["BR", 3, "pt", [177, 187, 200], [["São Paulo", "São Paulo"], ["Rio de Janeiro", "Rio de Janeiro"]]],
  ["SE", 3, "sv", [83, 94], [["Stockholm", "Stockholm"], ["Gothenburg", "Västra Götaland"]]],
  ["ES", 3, "es", [79, 88], [["Madrid", "Madrid"], ["Barcelona", "Catalonia"]]],
  ["JP", 2.5, "ja", [60, 126], [["Tokyo", "Tokyo"], ["Osaka", "Osaka"]]],
  ["UA", 2, "uk", [91, 176], [["Kyiv", "Kyiv"], ["Lviv", "Lviv"]]],
  ["CH", 2, "de", [62, 85], [["Zurich", "Zurich"], ["Geneva", "Geneva"]]],
  ["AU", 2, "en", [1, 101, 203], [["Sydney", "New South Wales"], ["Melbourne", "Victoria"]]],
  ["IT", 2, "it", [79, 93], [["Milan", "Lombardy"], ["Rome", "Lazio"]]],
  ["CZ", 1.5, "cs", [89, 185], [["Prague", "Prague"], ["Brno", "South Moravia"]]],
  ["SG", 1.5, "en", [116, 175], [["Singapore", "Singapore"]]],
  ["KR", 1, "ko", [121, 211], [["Seoul", "Seoul"]]],
  ["MX", 1, "es", [187, 189], [["Mexico City", "Mexico City"], ["Guadalajara", "Jalisco"]]],
  ["FI", 1, "fi", [84, 91], [["Helsinki", "Uusimaa"]]],
  ["AT", 1, "de", [80, 193], [["Vienna", "Vienna"]]],
  ["IE", 1, "en", [86, 87], [["Dublin", "Leinster"]]],
  ["NO", 0.8, "nb", [84, 129], [["Oslo", "Oslo"]]],
  ["PT", 0.8, "pt", [85, 188], [["Lisbon", "Lisbon"], ["Porto", "Porto"]]],
]
const GEO_W: W<number> = GEO.map((g, i) => [i, g[1]])

const DEVICE: W<string> = [["desktop", 58], ["mobile", 38], ["tablet", 4]]
const OS: Record<string, W<string>> = {
  desktop: [["macOS", 45], ["Windows", 41], ["Linux", 14]],
  mobile: [["iOS", 54], ["Android", 46]],
  tablet: [["iPadOS", 70], ["Android", 30]],
}
const BROWSER: Record<string, W<string>> = {
  macOS: [["Chrome", 50], ["Safari", 32], ["Firefox", 12], ["Edge", 3], ["Arc", 3]],
  Windows: [["Chrome", 62], ["Edge", 24], ["Firefox", 13], ["Opera", 1]],
  Linux: [["Firefox", 52], ["Chrome", 46], ["Opera", 2]],
  iOS: [["Safari", 84], ["Chrome", 14], ["Firefox", 2]],
  iPadOS: [["Safari", 90], ["Chrome", 10]],
  Android: [["Chrome", 82], ["Samsung Internet", 12], ["Firefox", 6]],
}
const VERSIONS: Record<string, number[]> = {
  Chrome: [131, 132, 133, 130], Safari: [18, 17], Firefox: [133, 134, 128], Edge: [131, 132], Arc: [131], Opera: [115],
  "Samsung Internet": [27, 26],
}
const SCREEN: Record<string, [number, number]> = { desktop: [1280, 2560], mobile: [360, 430], tablet: [768, 1180] }

const REFERRER: W<string> = [
  ["", 37], ["www.google.com", 22], ["news.ycombinator.com", 8], ["github.com", 7], ["duckduckgo.com", 4], ["www.reddit.com", 4],
  ["t.co", 3], ["www.linkedin.com", 3], ["www.bing.com", 3], ["lobste.rs", 2], ["mastodon.social", 2], ["dev.to", 1.5],
  ["stackoverflow.com", 1.5], ["www.producthunt.com", 1], ["kagi.com", 1], ["search.brave.com", 1],
]
// source, medium, campaign, terms, contents
const UTM: W<[string, string, string, string[], string[]]> = [
  [["newsletter", "email", "dec-digest", [""], ["header-link", "footer-link"]], 34],
  [["mastodon", "social", "launch-week", [""], ["post-1", "post-2", "thread"]], 14],
  [["partner", "referral", "integrations", [""], ["listing"]], 8],
  [["google", "cpc", "brand", ["xtrackr", "xtrackr analytics", "first party analytics"], ["ad-a", "ad-b"]], 22],
  [["google", "cpc", "competitor", ["plausible alternative", "ga4 alternative", "cookieless analytics"], ["ad-c"]], 12],
  [["linkedin", "paid-social", "q4-ops", [""], ["carousel", "single-image"]], 7],
  [["podcast", "audio", "changelog-fm", [""], [""]], 3],
]
const ENTRY: W<string> = [
  ["/", 36], ["/pricing", 9], ["/blog/first-party-analytics", 10], ["/blog/no-cookies-needed", 7], ["/blog/postgres-at-1b-events", 6],
  ["/docs", 6], ["/docs/install", 6], ["/docs/api", 3], ["/changelog", 3], ["/about", 2], ["/compare/google-analytics", 5],
  ["/compare/plausible", 3], ["/careers", 1], ["/login", 3],
]
const NEXT: W<string> = [
  ["/", 8], ["/pricing", 18], ["/docs", 10], ["/docs/install", 10], ["/docs/snippet", 6], ["/docs/api", 6], ["/docs/proxy", 4],
  ["/blog", 6], ["/about", 3], ["/changelog", 4], ["/signup", 9], ["/login", 4], ["/legal/privacy", 2], ["/compare/google-analytics", 3],
]
const PLANS = [2900, 4900, 4900, 9900, 19900]

export function generate(seed: number, scale: number, now: number): Dataset {
  const r = rng(seed)
  const ev: Ev[] = []
  const sessions: Session[] = []
  const DAY = 86_400_000
  const end = Math.floor(now / 60_000) * 60_000
  const days = 120
  const start = Math.floor(end / DAY) * DAY - (days - 1) * DAY
  const visitors: { bid: string; geo: number; city: number; device: string; os: string; browser: string; ip: string; sw: number }[] = []
  let id = 1_000_000
  let sn = 0
  for (let d = 0; d < days; d++) {
    const day0 = start + d * DAY
    const wd = new Date(day0).getUTCDay()
    const weekend = wd === 0 || wd === 6 ? 0.62 : 1
    // gentle growth, a Hacker News spike 40 days ago, noise
    const spike = d === days - 41 ? 3.1 : d === days - 40 ? 1.7 : 1
    const n = Math.round(150 * scale * weekend * spike * (0.8 + d * 0.004) * (0.85 + r() * 0.3))
    for (let k = 0; k < n; k++) {
      // hours peak 13-17 UTC (Europe afternoon, US morning)
      const hour = Math.min(23, Math.max(0, Math.round(14.5 + (r() + r() + r() - 1.5) * 9)))
      let t = day0 + hour * 3_600_000 + Math.floor(r() * 3_600_000)
      if (t > end) continue
      let v
      if (visitors.length > 50 && r() < 0.38) v = visitors[Math.floor(r() * visitors.length)]
      else {
        const geo = pick(r, GEO_W)
        const device = pick(r, DEVICE)
        const os = pick(r, OS[device])
        const browser = pick(r, BROWSER[os])
        const [lo, hi] = SCREEN[device]
        const octs = GEO[geo][3]
        v = {
          bid: "b" + (visitors.length + 1).toString(36).padStart(5, "0") + Math.floor(r() * 1e6).toString(36),
          geo,
          city: Math.floor(r() * GEO[geo][4].length),
          device,
          os,
          browser,
          ip: [octs[Math.floor(r() * octs.length)], Math.floor(r() * 256), Math.floor(r() * 256), 1 + Math.floor(r() * 254)].join("."),
          sw: Math.round((lo + r() * (hi - lo)) / 2) * 2,
        }
        visitors.push(v)
      }
      const g = GEO[v.geo]
      const [city, region] = g[4][v.city]
      const utm = r() < 0.13 ? pick(r, UTM) : null
      const referrer = utm ? (utm[0] === "google" ? "www.google.com" : utm[0] === "newsletter" ? "" : utm[0] === "mastodon" ? "mastodon.social" : utm[0] === "linkedin" ? "www.linkedin.com" : "") : pick(r, REFERRER)
      const vers = VERSIONS[v.browser]
      const base = {
        referrer,
        bid: v.bid,
        sid: "s" + (++sn).toString(36),
        cid: null as string | null,
        ip: v.ip,
        country: g[0],
        region,
        city,
        os: v.os,
        device: v.device,
        browser: v.browser,
        bver: vers[Math.floor(r() * r() * vers.length)],
        sw: v.sw,
        language: r() < 0.82 ? g[2] : "en",
        utm_source: utm?.[0] ?? "",
        utm_medium: utm?.[1] ?? "",
        utm_campaign: utm?.[2] ?? "",
        utm_term: utm ? utm[3][Math.floor(r() * utm[3].length)] : "",
        utm_content: utm ? utm[4][Math.floor(r() * utm[4].length)] : "",
        revenue: 0,
        si: sessions.length,
      }
      const first = ev.length
      let path = pick(r, ENTRY)
      // bounce about 45% of the time; engaged sessions read 2 to 9 pages
      const pages = r() < 0.45 ? 1 : 2 + Math.floor(r() * r() * 8)
      let pv = 0
      for (let p = 0; p < pages && t <= end; p++) {
        ev.push({ ...base, id: id++, ts: t, name: "pageview", path })
        pv++
        if (path === "/signup" && r() < 0.42) {
          t += 20_000 + Math.floor(r() * 90_000)
          ev.push({ ...base, id: id++, ts: t, name: "signup", path })
          if (r() < 0.5) {
            t += 30_000 + Math.floor(r() * 120_000)
            ev.push({ ...base, id: id++, ts: t, name: "pageview", path: "/checkout" })
            pv++
            if (r() < 0.6) {
              t += 40_000 + Math.floor(r() * 100_000)
              const cid = "cus_" + Math.floor(r() * 1e9).toString(36)
              ev.push({ ...base, id: id++, ts: t, name: "pageview", path: "/checkout/done", cid })
              ev.push({ ...base, id: id++, ts: t + 400, name: "order", path: "/checkout/done", cid, revenue: PLANS[Math.floor(r() * PLANS.length)] })
              pv++
              break
            }
          }
        }
        if (path.startsWith("/docs") && r() < 0.12) ev.push({ ...base, id: id++, ts: t + 15_000, name: "copy_snippet", path })
        if (path.startsWith("/blog") && r() < 0.06) ev.push({ ...base, id: id++, ts: t + 60_000, name: "outbound_click", path })
        if (path === "/pricing" && r() < 0.08) ev.push({ ...base, id: id++, ts: t + 25_000, name: "plan_toggle", path })
        t += 8_000 + Math.floor(r() * r() * 400_000)
        path = pick(r, NEXT)
      }
      if (ev.length === first) continue
      const last = ev.length - 1
      sessions.push({ first, last, pageviews: pv, seconds: Math.round((ev[last].ts - ev[first].ts) / 1000) })
    }
  }
  // Events are generated per session; the query engine wants time order for keyset pages.
  const order = ev.map((e, i) => [e.ts, i] as const).sort((a, b) => a[0] - b[0])
  const remap = new Int32Array(ev.length)
  const sorted = order.map(([, i], j) => ((remap[i] = j), ev[i]))
  sorted.forEach((e, j) => (e.id = 1_000_000 + j))
  return { ev: sorted, sessions: sessions.map((s) => ({ ...s, first: remap[s.first], last: remap[s.last] })) }
}
