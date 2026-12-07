import { useSyncExternalStore } from "react"

// Client routes live under /dashboard/; the server returns index.html for any of them.
export const BASE = "/dashboard/"

const subscribe = (fn: () => void) => {
  addEventListener("popstate", fn)
  return () => removeEventListener("popstate", fn)
}
const snapshot = () => location.pathname + location.search

// Current path (without the base) and search params; rerenders on navigation.
export function useRoute() {
  const href = useSyncExternalStore(subscribe, snapshot)
  const url = new URL(href, location.origin)
  return { page: url.pathname.slice(BASE.length).replace(/\/$/, ""), params: url.searchParams }
}

export function navigate(to: string, replace = false) {
  history[replace ? "replaceState" : "pushState"](null, "", to)
  dispatchEvent(new PopStateEvent("popstate"))
}

// Builds a dashboard href, dropping empty params.
export function href(page: string, params: Record<string, string | undefined>) {
  const q = new URLSearchParams()
  for (const [k, v] of Object.entries(params)) if (v) q.set(k, v)
  const s = q.toString()
  return BASE + page + (s ? "?" + s : "")
}

// Plain left clicks on internal links navigate without a reload.
export function onLink(e: React.MouseEvent<HTMLAnchorElement>) {
  if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
  e.preventDefault()
  navigate(e.currentTarget.getAttribute("href") ?? BASE)
}
