import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react"
import { App } from "./App"
import { createMock } from "../mock/api"
import { DataGrid } from "./DataGrid"
import { cellText, delta, duration, percent, short } from "./fmt"
import { clearCache, filtersOf, previous, rangeOf } from "./state"
import { draftOf } from "./Explore"
import { ticks } from "./Chart"

// Routes fetch through the same fake API that `bun run mock` serves.
function mockFetch() {
  const mock = createMock()
  const calls: string[] = []
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET"
    const body = init?.body ? JSON.parse(String(init.body)) : {}
    calls.push(`${method} ${url}${url.includes("insights/query") ? " " + JSON.stringify(body) : ""}`)
    const r = mock(method, url, body)
    return new Response(r.csv ?? (r.body === undefined ? null : JSON.stringify(r.body)), { status: r.status })
  })
  return calls
}

beforeEach(() => {
  history.replaceState(null, "", "/dashboard/")
  clearCache()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

async function signIn(password: string) {
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: " Dev@Example.com " } })
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: password } })
  fireEvent.submit(screen.getByLabelText("Password").closest("form")!)
}

test("sign in, overview, filter from a table, range, explore, settings, sign out", async () => {
  const calls = mockFetch()
  render(<App />)
  expect(await screen.findByText("Sign in with Microapps ID")).toBeTruthy()

  await signIn("nope")
  expect(await screen.findByText("Wrong email or password")).toBeTruthy()

  await signIn("dev")
  expect(await screen.findByText("Referrers")).toBeTruthy()
  expect(await screen.findByText("/pricing")).toBeTruthy()
  expect(screen.getByRole("img", { name: /Visitors per day/ })).toBeTruthy()
  const kpis = within(screen.getByRole("list", { name: "Key metrics" }))
  expect(kpis.getByText("Bounce rate")).toBeTruthy()
  expect(calls.some((c) => c.startsWith("POST /api/insights/query") && c.includes('"granularity":"day"'))).toBe(true)

  // A click on a top-N row adds a global filter, and every query carries it.
  fireEvent.click(screen.getByText("/pricing"))
  expect(location.search).toContain("f=page:eq:/pricing")
  expect(await screen.findByRole("button", { name: /Remove filter Page/ })).toBeTruthy()
  await screen.findAllByText("/pricing")
  expect(calls.at(-1)).toContain('"filters":[{"dim":"page","op":"eq","value":"/pricing"}]')

  fireEvent.click(screen.getByRole("button", { name: "7d" }))
  expect(location.search).toContain("range=7d")

  // Explore with three dimensions from the URL; Enter in the builder runs.
  fireEvent.keyDown(document.body, { key: "x" })
  expect(location.pathname).toBe("/dashboard/explore")
  expect(await screen.findByRole("grid", { name: "Query result" })).toBeTruthy()
  fireEvent.change(screen.getByLabelText("Dimension 2"), { target: { value: "country" } })
  fireEvent.change(screen.getByLabelText("Dimension 3"), { target: { value: "device" } })
  expect(screen.getByText("Changes not run yet")).toBeTruthy()
  fireEvent.keyDown(screen.getByLabelText("Dimension 3"), { key: "Enter" })
  expect(location.search).toContain("d=page,country,device")
  await screen.findByText(/server \d+ ms/)
  expect(calls.at(-1)).toContain('"dimensions":["page","country","device"]')

  fireEvent.click(screen.getByRole("link", { name: /Settings/ }))
  expect(location.pathname).toBe("/dashboard/settings")
  expect(await screen.findByText("alice@example.com")).toBeTruthy()

  // Destructive actions ask inline first.
  fireEvent.click(screen.getByText("Rotate token"))
  expect(calls).not.toContain("POST /api/workspaces/w1/webhook")
  fireEvent.click(within(screen.getByRole("group", { name: /stops working/ })).getByText("Rotate token"))
  expect(await screen.findByText(/Shown once/)).toBeTruthy()

  fireEvent.click(screen.getByText("Sign out"))
  expect(await screen.findByLabelText("Password")).toBeTruthy()
})

test("site without data offers the install snippet", async () => {
  mockFetch()
  history.replaceState(null, "", "/dashboard/?w=w1&site=shop.example.org")
  render(<App />)
  await signIn("dev")
  fireEvent.click(await screen.findByText("View install snippet"))
  expect(location.search).toContain("install=shop.example.org")
  expect(await screen.findByText(/Paste it into every page of shop.example.org/)).toBeTruthy()
})

test("workspace without sites offers to add one", async () => {
  mockFetch()
  history.replaceState(null, "", "/dashboard/?w=w2")
  render(<App />)
  await signIn("dev")
  expect(await screen.findByText("Side project has no sites yet")).toBeTruthy()
  fireEvent.change(screen.getByLabelText("Site hostname"), { target: { value: "new.example" } })
  fireEvent.click(screen.getByText("Add site"))
  expect((await screen.findAllByText("new.example")).length).toBeGreaterThan(0)
})

test("command palette runs a command", async () => {
  mockFetch()
  render(<App />)
  await signIn("dev")
  await screen.findByText("Referrers")
  fireEvent.keyDown(window, { key: "k", ctrlKey: true })
  const input = await screen.findByPlaceholderText("Type a command or a view")
  fireEvent.change(input, { target: { value: "break city" } })
  fireEvent.keyDown(input, { key: "Enter" })
  expect(location.pathname).toBe("/dashboard/explore")
  expect(location.search).toContain("d=city")
})

test("OIDC callback errors read as sentences", async () => {
  mockFetch()
  history.replaceState(null, "", "/dashboard/?error=not_linked")
  render(<App />)
  expect(await screen.findByText(/No xtrackr account is linked to that Microapps ID account/)).toBeTruthy()
})

test("grid renders only the visible window of 100k rows, sorts, selects and copies TSV", async () => {
  const rows = Array.from({ length: 100_000 }, (_, i) => [`/page/${i}`, i, (i % 97) / 97, i * 3])
  const columns = [
    { key: "page", label: "Page" },
    { key: "n", label: "Visitors", type: "int" as const, bar: true },
    { key: "b", label: "Bounce", type: "percent" as const },
    { key: "v", label: "Views", type: "int" as const },
  ]
  const copied: string[] = []
  vi.stubGlobal("navigator", { clipboard: { writeText: (s: string) => copied.push(s) } })
  const clicked: unknown[] = []
  render(<DataGrid label="Big" columns={columns} rows={rows} onRowClick={(r, k) => clicked.push([r[0], k])} />)
  const grid = screen.getByRole("grid", { name: "Big" })
  const cells = grid.querySelectorAll('[role="gridcell"]').length
  expect(cells).toBeGreaterThan(0)
  expect(cells).toBeLessThan(60 * 4)
  expect(grid.getAttribute("aria-rowcount")).toBe("100001")

  fireEvent.click(screen.getByRole("columnheader", { name: /Visitors/ }))
  expect(grid.querySelector('[data-r="0"] [data-c="0"]')!.textContent).toBe("/page/99999")
  fireEvent.mouseDown(grid.querySelector('[data-r="0"] [data-c="0"]')!)
  fireEvent.keyDown(grid, { key: "ArrowRight", shiftKey: true })
  fireEvent.keyDown(grid, { key: "ArrowDown", shiftKey: true })
  fireEvent.keyDown(grid, { key: "c", ctrlKey: true })
  expect(copied[0]).toBe("/page/99999\t99999\n/page/99998\t99998")
  fireEvent.keyDown(grid, { key: "Enter" })
  expect(clicked[0]).toEqual(["/page/99998", "n"])
  await act(async () => {})
})

test("url state: ranges, filters, explore drafts", () => {
  const now = new Date("2026-12-07T23:30:00Z")
  expect(rangeOf(new URLSearchParams("range=7d"), now)).toMatchObject({ from: "2026-12-01", to: "2026-12-08", days: 7 })
  expect(rangeOf(new URLSearchParams("from=2026-11-01&to=2026-11-30"), now)).toMatchObject({ key: "custom", to: "2026-12-01", days: 30 })
  expect(previous(rangeOf(new URLSearchParams("range=7d"), now))).toMatchObject({ from: "2026-11-24", to: "2026-12-01" })
  expect(filtersOf(new URLSearchParams("f=page:contains:/a:b&f=bad"))).toEqual([{ dim: "page", op: "contains", value: "/a:b" }])
  expect(draftOf(new URLSearchParams("m=pageviews,nope&d=country,city,os,device&s=country&g=week"))).toEqual({
    metrics: ["pageviews"],
    dims: ["country", "city", "os"],
    g: "week",
    sort: "country",
    desc: false,
    limit: 1000,
  })
})

test("formatting", () => {
  expect(cellText("money", 123456)).toBe("1,234.56")
  expect(cellText("percent", 0.4512)).toBe("45.1%")
  expect(cellText("country", "DE")).toBe("DE  Germany")
  expect(cellText("string", "")).toBe("(none)")
  expect(cellText("hour", 7)).toBe("07:00")
  expect(duration(185)).toBe("3m 05s")
  expect(short(12345)).toBe("12.3K")
  expect(percent(0.071)).toBe("7.1%")
  expect(delta(112, 100)).toBeCloseTo(0.12)
  expect(delta(5, 0)).toBeNull()
  expect(ticks(430)).toEqual([0, 100, 200, 300, 400, 500])
})
