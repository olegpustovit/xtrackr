// Builds the DataGrid perf page (perf.html) in production mode into /tmp/xt-perf-dist, outside dist/.
import { build } from "vite"
await build({
  root: new URL("..", import.meta.url).pathname,
  base: "/",
  logLevel: "warn",
  build: { outDir: "/tmp/xt-perf-dist", emptyOutDir: true, rolldownOptions: { input: new URL("../perf.html", import.meta.url).pathname } },
})
