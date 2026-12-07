import { afterEach, expect, test, vi } from "vitest"
import { cleanup, fireEvent, render, screen } from "@testing-library/react"
import { App } from "./App"
import { fillDays, money, range } from "./report"
import report from "../fixtures/report.json"
import sites from "../fixtures/sites.json"

// Fake server: token "dev" logs in, everything else is 401 until then.
function mockFetch() {
  let authed = false
  const calls: string[] = []
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    calls.push(`${init?.method ?? "GET"} ${url}`)
    const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
    if (url === "/api/login") {
      authed = JSON.parse(String(init?.body)).token === "dev"
      return new Response(null, { status: authed ? 204 : 401 })
    }
    if (url === "/api/logout") return (authed = false), new Response(null, { status: 204 })
    if (!authed) return new Response(null, { status: 401 })
    if (url === "/api/sites") return json(sites)
    return json(report)
  })
  return calls
}

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

test("login, report, logout", async () => {
  const calls = mockFetch()
  render(<App />)
  const input = await screen.findByLabelText("Admin token")

  fireEvent.change(input, { target: { value: "nope" } })
  fireEvent.click(screen.getByText("Log in"))
  expect(await screen.findByText("Wrong token")).toBeTruthy()

  fireEvent.change(input, { target: { value: "dev" } })
  fireEvent.click(screen.getByText("Log in"))
  expect(await screen.findByText("Top pages")).toBeTruthy()
  expect(screen.getByText("/pricing")).toBeTruthy()
  expect(screen.getByRole("img", { name: /per day/ })).toBeTruthy()
  const { from, to } = range(30)
  expect(calls).toContain(`GET /api/report?site=example.com&from=${from}&to=${to}`)

  fireEvent.click(screen.getByText("7 days"))
  expect(calls).toContain(`GET /api/report?site=example.com&from=${range(7).from}&to=${to}`)

  fireEvent.click(screen.getByText("Log out"))
  expect(await screen.findByLabelText("Admin token")).toBeTruthy()
})

test("range is UTC with exclusive end", () => {
  expect(range(7, new Date("2026-12-07T23:30:00-05:00"))).toEqual({ from: "2026-12-02", to: "2026-12-09" })
  expect(range(30, new Date("2026-12-07T10:00:00Z"))).toEqual({ from: "2026-11-08", to: "2026-12-08" })
})

test("fillDays adds missing days as zeros", () => {
  const d = fillDays([{ day: "2026-12-02", pageviews: 5, visitors: 2, sessions: 3, conversions: 0 }], "2026-12-01", "2026-12-04")
  expect(d.map((x) => [x.day, x.pageviews])).toEqual([["2026-12-01", 0], ["2026-12-02", 5], ["2026-12-03", 0]])
})

test("money formats cents", () => {
  expect(money(123456)).toBe("1,234.56")
})
