import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react"
import { App } from "./App"
import { createMock } from "../mock/api"
import { delta, fillDays, money, range, share, short } from "./report"

// Routes fetch through the same fake API that `bun run mock` serves.
function mockFetch() {
  const mock = createMock()
  const calls: string[] = []
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET"
    calls.push(`${method} ${url}`)
    const r = mock(method, url, init?.body ? JSON.parse(String(init.body)) : {})
    return new Response(r.body === undefined ? null : JSON.stringify(r.body), { status: r.status })
  })
  return calls
}

beforeEach(() => history.replaceState(null, "", "/dashboard/"))
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

async function signIn(password: string) {
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: " Dev@Example.com " } })
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: password } })
  fireEvent.submit(screen.getByLabelText("Password").closest("form")!)
}

test("sign in, report, presets, settings, sign out", async () => {
  const calls = mockFetch()
  render(<App />)
  expect(await screen.findByText("Sign in with Microapps ID")).toBeTruthy()

  await signIn("nope")
  expect(await screen.findByText("Wrong email or password")).toBeTruthy()

  await signIn("dev")
  expect(await screen.findByText("Top pages")).toBeTruthy()
  expect(screen.getByText("/pricing")).toBeTruthy()
  expect(screen.getByRole("img", { name: /per day/ })).toBeTruthy()
  expect(calls).toContain("POST /api/auth/login")
  const { from, to } = range(30)
  expect(calls).toContain(`GET /api/report?site=example.com&from=${from}&to=${to}`)
  const kpis = within(document.querySelector<HTMLElement>(".kpis")!)
  expect(kpis.getByText("12%").parentElement?.className).toBe("pos")
  expect(kpis.getByText("7%").parentElement?.className).toBe("neg")

  fireEvent.click(screen.getByText("7 days"))
  expect(location.search).toBe("?w=w1&site=example.com&range=7d")
  expect(calls).toContain(`GET /api/report?site=example.com&from=${range(7).from}&to=${to}`)

  fireEvent.click(screen.getByText("Settings"))
  expect(location.pathname).toBe("/dashboard/settings")
  expect(await screen.findByText("alice@example.com")).toBeTruthy()

  // Destructive actions ask inline first.
  fireEvent.click(screen.getByText("Rotate token"))
  expect(calls).not.toContain("POST /api/workspaces/w1/webhook")
  fireEvent.click(within(screen.getByRole("group", { name: /stops working/ })).getByText("Rotate token"))
  expect(await screen.findByText(/Shown once/)).toBeTruthy()

  fireEvent.change(screen.getByPlaceholderText("name@company.com"), { target: { value: "nobody@example.com" } })
  fireEvent.submit(screen.getByPlaceholderText("name@company.com").closest("form")!)
  expect(await screen.findByText("No user has that email")).toBeTruthy()
  fireEvent.change(screen.getByPlaceholderText("name@company.com"), { target: { value: "carol@example.com" } })
  fireEvent.submit(screen.getByPlaceholderText("name@company.com").closest("form")!)
  expect(await screen.findByText("carol@example.com")).toBeTruthy()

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

test("OIDC callback errors read as sentences", async () => {
  mockFetch()
  history.replaceState(null, "", "/dashboard/?error=not_linked")
  render(<App />)
  expect(await screen.findByText(/No xtrackr account is linked to that Microapps ID account/)).toBeTruthy()
})

test("range is UTC with exclusive end", () => {
  expect(range(7, new Date("2026-12-07T23:30:00-05:00"))).toEqual({ from: "2026-12-02", to: "2026-12-09" })
  expect(range(1, new Date("2026-12-07T10:00:00Z"))).toEqual({ from: "2026-12-07", to: "2026-12-08" })
})

test("fillDays adds missing days as zeros", () => {
  const d = fillDays([{ day: "2026-12-02", pageviews: 5, visitors: 2, sessions: 3, conversions: 0 }], "2026-12-01", "2026-12-04")
  expect(d.map((x) => [x.day, x.pageviews])).toEqual([["2026-12-01", 0], ["2026-12-02", 5], ["2026-12-03", 0]])
})

test("formatting and deltas", () => {
  expect(money(123456)).toBe("1,234.56")
  expect(short(12345)).toBe("12,345")
  expect(share(1, 400)).toBe("<1%")
  expect(share(0, 0)).toBe("0%")
  expect(share(1, 3)).toBe("33%")
  expect(short(123456)).toBe("123.5k")
  expect(short(2_000_000)).toBe("2M")
  expect(delta(112, 100)).toBe(12)
  expect(delta(92, 100)).toBe(-8)
  expect(delta(5, 0)).toBeNull()
})
