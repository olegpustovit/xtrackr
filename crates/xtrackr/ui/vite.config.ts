import type { IncomingMessage, ServerResponse } from "node:http"
import { defineConfig } from "vitest/config"
import type { Connect, Plugin } from "vite"
import react, { reactCompilerPreset } from "@vitejs/plugin-react"
import babel from "@rolldown/plugin-babel"
import { createMock } from "./mock/api"

// Local xtrackr server (SERVER__ADDRESS in the README).
const server = "http://127.0.0.1:3000"

// Mock mode (`bun run mock`): answers /api/* from fixtures/ (mock/api.ts) so the UI runs without the server.
// Sign in as dev / dev.
function mockApi(): Plugin {
  const mock = createMock()
  const handle: Connect.NextHandleFunction = (req: IncomingMessage, res: ServerResponse) => {
    let body = ""
    req.on("data", (c) => (body += c))
    req.on("end", () => {
      const reply = mock(req.method ?? "GET", "/api" + (req.url ?? ""), body ? JSON.parse(body) : {})
      res.statusCode = reply.status
      if (reply.csv !== undefined) return res.setHeader("Content-Type", "text/csv"), res.end(reply.csv)
      if (reply.body !== undefined) res.setHeader("Content-Type", "application/json")
      res.end(reply.body === undefined ? undefined : JSON.stringify(reply.body))
    })
  }
  // Client routes: any /dashboard/* path gets index.html, as the server does.
  const spa: Connect.NextHandleFunction = (req, _res, next) => {
    if (req.url?.startsWith("/dashboard/") && !/\.\w+(\?|$)/.test(req.url)) req.url = "/dashboard/"
    next()
  }
  return {
    name: "mock-api",
    configureServer: (s) => void s.middlewares.use("/api", handle),
    configurePreviewServer: (s) => {
      s.middlewares.use("/api", handle)
      s.middlewares.use(spa)
    },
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
