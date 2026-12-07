// Fails the build unless dist holds exactly the three embedded files and JS stays in budget.
import { readFileSync, readdirSync } from "node:fs"
import { gzipSync } from "node:zlib"

const dist = new URL("../dist/", import.meta.url)
const files = readdirSync(dist).sort()
const fail = (msg: string) => (console.error(msg), process.exit(1))
if (files.join() !== "app.css,app.js,index.html") fail(`dist must hold app.css, app.js, index.html; got ${files.join(", ")}`)
const html = readFileSync(new URL("index.html", dist), "utf8")
for (const ref of ['src="/dashboard/app.js"', 'href="/dashboard/app.css"'])
  if (!html.includes(ref)) fail(`index.html does not reference ${ref}`)
const gz = (f: string) => gzipSync(readFileSync(new URL(f, dist))).length
const js = gz("app.js")
const css = gz("app.css")
console.log(`app.js ${(js / 1024).toFixed(1)} KB gzip, app.css ${(css / 1024).toFixed(1)} KB gzip`)
// React 19 + react-dom alone is about 70 KB gzip; the app adds a few KB on top.
if (js > 80 * 1024) fail("app.js over 80 KB gzip")
if (css > 10 * 1024) fail("app.css over 10 KB gzip")
