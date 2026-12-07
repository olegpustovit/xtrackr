import { readFileSync } from "node:fs"
import type { IncomingMessage, ServerResponse } from "node:http"
import { defineConfig } from "vitest/config"
import type { Connect, Plugin } from "vite"
import react, { reactCompilerPreset } from "@vitejs/plugin-react"
import babel from "@rolldown/plugin-babel"

// Local xtrackr server (SERVER__ADDRESS in the README).
const server = "http://127.0.0.1:3000"

// Mock mode (`bun run mock`): answers /api/* from fixtures/ so the UI runs without the server.
// The token "dev" logs in; any other token gets 401.
function mockApi(): Plugin {
  let authed = false
  const fixture = (name: string) => readFileSync(new URL(`./fixtures/${name}.json`, import.meta.url))
  const handle: Connect.NextHandleFunction = (req: IncomingMessage, res: ServerResponse) => {
    const path = (req.url ?? "").split("?")[0]
    const send = (status: number, body?: Buffer) => {
      res.statusCode = status
      if (body) res.setHeader("Content-Type", "application/json")
      res.end(body)
    }
    if (req.method === "POST" && path === "/login") {
      let body = ""
      req.on("data", (c) => (body += c))
      req.on("end", () => {
        authed = JSON.parse(body || "{}").token === "dev"
        send(authed ? 204 : 401)
      })
      return
    }
    if (req.method === "POST" && path === "/logout") return (authed = false), send(204)
    if (!authed) return send(401)
    if (path === "/sites") return send(200, fixture("sites"))
    if (path === "/report") return send(200, fixture("report"))
    send(404)
  }
  return {
    name: "mock-api",
    configureServer: (s) => void s.middlewares.use("/api", handle),
    configurePreviewServer: (s) => void s.middlewares.use("/api", handle),
  }
}

export default defineConfig(({ mode }) => ({
  base: "/dashboard/",
  publicDir: false,
  plugins: [react(), babel({ presets: [reactCompilerPreset()] }), mode === "mock" && mockApi()],
  server: { proxy: mode === "mock" ? undefined : { "/api": server } },
  // The Rust binary embeds exactly dist/index.html, app.js and app.css.
  build: {
    outDir: "dist",
    emptyOutDir: true,
    assetsDir: "",
    cssCodeSplit: false,
    modulePreload: false,
    assetsInlineLimit: () => true,
    rolldownOptions: { output: { entryFileNames: "app.js", assetFileNames: "app[extname]" } },
  },
  test: { environment: "happy-dom" },
}))
