import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react"
import { App } from "./App"
import { createMock } from "../mock/api"
import { rawEvents } from "../mock/insights"
import { clearCache } from "./state"
import { funnelRows, stepsOf } from "./Funnels"
import { PAGE } from "./Events"
import { POLL_MS, reuse } from "./Realtime"

function mockFetch(opts?: { insights?: boolean }) {
  const mock = createMock(opts)
  const calls: string[] = []
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET"
    const body = init?.body ? JSON.parse(String(init.body)) : {}
    calls.push(`${method} ${url}${method === "GET" ? "" : " " + JSON.stringify(body)}`)
    const r = mock(method, url, body)
    return new Response(r.body === undefined ? null : JSON.stringify(r.body), { status: r.status })
  })
  return calls
}
async function open(path: string, opts?: { insights?: boolean }) {
  const calls = mockFetch(opts)
  history.replaceState(null, "", path)
  render(<App />)
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "dev@example.com" } })
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "dev" } })
  fireEvent.submit(screen.getByLabelText("Password").closest("form")!)
  return calls
}

beforeEach(() => clearCache())
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test("funnel math: conversion from the previous step and from the start", () => {
  expect(funnelRows([1000, 400, 100, 0])).toEqual([
    { n: 1000, fromPrev: 1, fromStart: 1, dropped: 0 },
    { n: 400, fromPrev: 0.4, fromStart: 0.4, dropped: 600 },
    { n: 100, fromPrev: 0.25, fromStart: 0.1, dropped: 300 },
    { n: 0, fromPrev: 0, fromStart: 0, dropped: 100 },
  ])
  // Nobody at the start: no division by zero.
  expect(funnelRows([0, 0]).map((r) => [r.fromPrev, r.fromStart])).toEqual([[0, 0], [0, 0]])
  expect(stepsOf(new URLSearchParams("st=page:contains:/docs&st=event:eq:a:b&st=bad"))).toEqual([
    { kind: "page", op: "contains", value: "/docs" },
    { kind: "event", op: "eq", value: "a:b" },
  ])
})

test("funnel steps run from the URL and the grid shows both conversions", async () => {
  const calls = await open("/dashboard/funnels?w=w1&site=example.com&range=90d&st=page:eq:/&st=page:eq:/pricing")
  const grid = await screen.findByRole("grid", { name: "Funnel steps" })
  const post = calls.find((c) => c.startsWith("POST /api/insights/funnel"))!
  expect(post).toContain('"steps":[{"kind":"page","op":"eq","value":"/"},{"kind":"page","op":"eq","value":"/pricing"}]')
  expect(post).toContain('"window":null')

  // Edit: a third step and a window, then Run writes them to the URL.
  fireEvent.click(screen.getByText("+ Add step"))
  expect(screen.getByText("Fill in every step")).toBeTruthy()
  fireEvent.change(screen.getByLabelText("Step 3 kind"), { target: { value: "event" } })
  fireEvent.change(screen.getByLabelText("Step 3 value"), { target: { value: "signup" } })
  fireEvent.change(screen.getByLabelText("Window"), { target: { value: "86400" } })
  fireEvent.click(screen.getByText("Run"))
  expect(location.search).toContain("st=page:eq:/&st=page:eq:/pricing&st=event:eq:signup&fw=86400")
  await screen.findByText(/3\. Event signup/)
  expect(calls.at(-1)).toContain('"window":86400')

  // The grid's percentages are the display of funnelRows over the returned counts.
  const rows = within(grid).getAllByRole("row").slice(1)
  expect(rows).toHaveLength(3)
  const cells = rows.map((r) => within(r).getAllByRole("gridcell").map((c) => c.textContent))
  const n = cells.map((c) => Number(c[1]!.replace(/,/g, "")))
  const expected = funnelRows(n)
  cells.forEach((c, i) => {
    expect(c[2]).toBe(`${(expected[i].fromPrev * 100).toFixed(1)}%`)
    expect(c[3]).toBe(`${(expected[i].fromStart * 100).toFixed(1)}%`)
  })
  expect(n[0]).toBeGreaterThan(n[1])
})

test("events: keyset pages continue from the last id, without gaps or repeats", async () => {
  const site = "example.com", from = new Date(Date.now() - 7 * 86_400_000).toISOString(), to = new Date(Date.now() + 86_400_000).toISOString()
  const a = rawEvents(site, from, to, null, 50)
  const b = rawEvents(site, from, to, a.next, 50)
  const ids = [...a.rows, ...b.rows].map((r) => Number(r[0]))
  expect(ids).toEqual(rawEvents(site, from, to, null, 100).rows.map((r) => Number(r[0])))
  expect(new Set(ids).size).toBe(100)
  expect(ids.every((id, i) => i === 0 || id < ids[i - 1])).toBe(true)
  // Truncated IPs end in .0; off stores none.
  const ip = a.columns.findIndex((c) => c.name === "ip")
  expect(rawEvents(site, from, to, null, 20, "truncated").rows.every((r) => r[ip] === null || String(r[ip]).endsWith(".0"))).toBe(true)
  expect(rawEvents(site, from, to, null, 20, "off").rows.every((r) => r[ip] === null)).toBe(true)
})

test("events view loads the next page near the end and opens a row", async () => {
  const calls = await open("/dashboard/events?w=w1&site=example.com&range=7d&f=device:eq:mobile")
  const grid = await screen.findByRole("grid", { name: "Events" })
  await screen.findByText(`${PAGE} events so far`)
  const first = calls.filter((c) => c.startsWith("GET /api/insights/events"))
  expect(first).toHaveLength(1)
  expect(first[0]).not.toContain("before=")
  expect(first[0]).toContain("f=device%3Aeq%3Amobile")

  // Scroll to the bottom: the next page is asked for with before=<last id of the first page>.
  const scroller = grid.querySelector(".dg-scroll") as HTMLElement
  scroller.scrollTop = PAGE * 24
  await act(async () => {
    fireEvent.scroll(scroller)
    await new Promise((r) => setTimeout(r, 50))
  })
  await screen.findByText(`${2 * PAGE} events so far`)
  const pages = calls.filter((c) => c.startsWith("GET /api/insights/events"))
  expect(pages).toHaveLength(2)
  expect(pages[1]).toMatch(/before=\d+/)

  scroller.scrollTop = 0
  await act(async () => {
    fireEvent.scroll(scroller)
    await new Promise((r) => setTimeout(r, 50))
  })
  fireEvent.click(grid.querySelector('[data-r="0"] [data-c="1"]')!)
  const detail = await screen.findByText("Event ID")
  expect(detail.closest("dl")!.textContent).toContain("mobile")
  expect(screen.getByText(/IP geolocation by/).textContent).toBe("IP geolocation by DB-IP (db-ip.com), CC BY 4.0")
})

test("settings: owners change IP storage, members only read it", async () => {
  const calls = await open("/dashboard/settings?w=w3")
  const full = await screen.findByRole("radio", { name: /Full/ })
  expect((full as HTMLInputElement).checked).toBe(true)
  expect(full.closest("fieldset")!.disabled).toBe(true)
  expect(screen.getByText("Only owners can change this.")).toBeTruthy()
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull()

  fireEvent.change(screen.getByLabelText("Workspace"), { target: { value: "w1" } })
  const off = await screen.findByRole("radio", { name: /Off/ })
  await vi.waitFor(() => expect(off.closest("fieldset")!.disabled).toBe(false))
  fireEvent.click(off)
  fireEvent.click(screen.getByRole("button", { name: "Save" }))
  expect(await screen.findByText(/Saved/)).toBeTruthy()
  expect(calls).toContain('PUT /api/workspaces/w1/insights {"ip_mode":"off"}')
})

test("realtime polls every 5 s only while the tab is visible", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true })
  const calls = await open("/dashboard/realtime?w=w1&site=example.com")
  await screen.findByText(/Live, updated/)
  const n = () => calls.filter((c) => c.includes("/insights/realtime")).length
  expect(n()).toBe(1)
  await act(() => vi.advanceTimersByTimeAsync(POLL_MS))
  expect(n()).toBe(2)

  let hidden = true
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden })
  await act(async () => void document.dispatchEvent(new Event("visibilitychange")))
  expect(screen.getByText("Paused")).toBeTruthy()
  await act(() => vi.advanceTimersByTimeAsync(POLL_MS * 4))
  expect(n()).toBe(2)

  hidden = false
  await act(async () => void document.dispatchEvent(new Event("visibilitychange")))
  expect(n()).toBe(3)
  // @ts-expect-error restore the prototype getter
  delete document.hidden
})

test("unchanged realtime rows keep their identity", () => {
  const a = [["/", 3], ["/docs", 2]]
  expect(reuse(a, [["/", 3], ["/docs", 2]])).toBe(a)
  const b = reuse(a, [["/", 4], ["/docs", 2]])
  expect(b).not.toBe(a)
  expect(b[1]).toBe(a[1])
})

test("a server without insights hides its views", async () => {
  await open("/dashboard/events?w=w1&site=example.com", { insights: false })
  expect(await screen.findByText("Events is not available")).toBeTruthy()
  const rail = screen.getByRole("navigation", { name: "Views" })
  expect(within(rail).queryByText("Realtime")).toBeNull()
  expect(within(rail).getByText("Explore")).toBeTruthy()
  fireEvent.click(screen.getByText("Go to Overview"))
  expect(await screen.findByText("Referrers")).toBeTruthy()
})
