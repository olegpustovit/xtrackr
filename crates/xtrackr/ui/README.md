# xtrackr dashboard UI

Vite + React 19 (React Compiler) + TypeScript, plain CSS, Bun, Vitest. Builds to exactly `dist/index.html`, `dist/app.js`,
`dist/app.css` (served from `/dashboard/`, embedded in the Rust binary; `bun run build` checks the files and the gzip budget).

```sh
bun install
bun run mock        # dev server on fake data (mock/), sign in as dev@example.com / dev
bun run dev         # dev server proxying /api to the local xtrackr server
bun run test && bun run typecheck && bun run lint && bun run build
```

## Layout

| File | What |
|---|---|
| `src/App.tsx` | Auth gate, app shell (top bar, rail, command palette), routes, `View` props, `VIEWS`, `viewHref` |
| `src/state.ts` | URL state (range, filters, `setParams`), `useData` cache hook, `runQuery` |
| `src/fmt.ts` | Intl formatters (created once), column types, metric/dimension labels |
| `src/DataGrid.tsx` | Virtualized grid |
| `src/Chart.tsx` | `TimeChart`, `Sparkline`, `BarChart`, `useSize` |
| `src/Split.tsx` | Draggable split panes |
| `src/ui.tsx` | `Pane`, `Seg`, `Field`, `Confirm`, `Code`, `Copy`, `Err`, `GeoCredit` (DB-IP attribution, required wherever geo data shows), `NoSite` |
| `src/Filters.tsx` | Global filter chips (`FilterBar`) and editable rows (`FilterRows`) |
| `src/Overview.tsx`, `src/Explore.tsx` | Views |
| `src/Realtime.tsx` | Polls `/api/insights/realtime` every 5 s while the tab is visible; `reuse` keeps unchanged rows as the same objects |
| `src/Funnels.tsx` | Steps in the URL (`?st=kind:op:value` repeated, `?fw=` window seconds), `funnelRows` conversion math |
| `src/Events.tsx` | Raw events, keyset pages of 200 (`before=<last id>`, global filters as repeated `f=`), detail pane |
| `src/Settings.tsx`, `src/SignIn.tsx` | Account screens |
| `mock/` | Fake API (`api.ts`), synthetic 120-day event stream (`data.ts`), insights endpoints (`insights.ts`) |
| `perf.html`, `src/perf.tsx` | Dev-only grid scroll benchmark (not in the build) |

## Adding a view

Add the view to `VIEWS` and a branch in `Shell` in `App.tsx`; it receives
`View`: `{ ctx, ws, site, range, params }` (`range` has `from`/`to` as UTC dates, `to` exclusive; use `stampOf(date)` for the
insights API). Filters are `filtersOf(params)`. Fill the content area with `Pane`s and `Split`s; the page itself never scrolls.
Shortcuts and palette entries come from `VIEWS`. Views in `INSIGHTS_ONLY` are hidden when `GET /api/insights/meta` returns 404
(a server built without insights).

## Components

### `DataGrid`
Renders only the visible rows and columns; 100k rows scroll at 60 fps (perf page below).
| Prop | Type | |
|---|---|---|
| `columns` | `GridColumn[]` | `{ key, label, type?: ColType, width?, bar? }`. Numeric types align right in monospace; `bar` draws a share bar |
| `rows` | `unknown[][]` | Columnar rows, same order as `columns` (the insights API shape) |
| `label` | `string` | Accessible name |
| `defaultSort` | `{ key, desc }` | Uncontrolled: header clicks sort locally (index permutation, rows untouched) |
| `sort`, `onSort` | | Controlled: rows are already sorted (for example by the server); header clicks call `onSort` |
| `totals` | `unknown[]` | Sticky totals row under the header |
| `onRowClick` | `(row, columnKey) => void` | Click (or double click with `activate="dblclick"`) and Enter |
| `fit` | `boolean` | Widen the first column to fill the width |
| `rowHeight` | `number` | Default 24 |
| `empty` | `ReactNode` | Shown with no rows |
| `className` | `string` | `compact` hides row lines (top-N tables) |
| `onEnd` | `() => void` | Called when the visible window is within a screen of the last row (load the next page) |

Keyboard: arrows, Shift+arrows (extend), Ctrl+arrows, Home/End, Ctrl+Home/End, PageUp/PageDown, Ctrl+A, Ctrl+C (TSV of the
selection, raw values), Enter, Escape. Headers: click sorts, drag reorders, drag the right edge resizes.
`ColType`: `string int float percent duration money time country weekday hour` (`colType(name, apiType)` maps query columns).

### `TimeChart`
`{ points: {t, v}[], compare?: number[], label, name, format, axis, tickLabel, tipLabel }`. Fills its parent; crosshair tooltip;
`compare` is the previous period (dashed gray), aligned by index.

### `BarChart`, `Sparkline`
`BarChart { items: {key, v}[], label, format }` horizontal bars. `Sparkline { values, w?, h? }`.

### `Split`
`{ id, dir?: "row" | "column", initial?: 0..1, min?: px, children: [a, b] }`. Drag or arrow keys move the divider, double click
resets; the fraction is kept in localStorage under `xt.split.<id>`. A null second child hides the divider and the first
fills the space without remounting (detail panes).

### `Pane`, `Seg`
`Pane { title, actions?, className?, children }`: header row (28px) plus a scrolling body. `Seg { value, options: [value, label][], onChange, label }`.

### `useData(key, load)`
`{ data, loading, error }`. Results are cached by key; while a new key loads the previous data stays on screen (`loading` dims panes).
A 401 from any call sends the app back to sign-in.

### State helpers (`state.ts`)
`rangeOf(params)`, `previous(range)`, `granularityFor(range)`, `filtersOf(params)`, `addFilter(f)`, `removeFilter(i)`,
`setParams(patch, { page?, replace? })`, `runQuery(query)`.

## Design rules

Light first (dark follows `prefers-color-scheme`). Tokens are CSS variables at the top of `app.css`: `--bg` near-white, `--line`
hairlines between panes (no cards, no shadows), one accent `--accent` for selection and the primary series, muted `--pos`/`--neg`
always paired with a sign. UI text 12-13px sans; every number in `--mono` with tabular figures. Rows 24px, pane headers 28px, 4px grid.

## Grid benchmark

`bun scripts/perf-build.ts` builds `perf.html` (100k rows x 12 columns) in production mode into `/tmp/xt-perf-dist`; serve it and call
`await runPerf("slow" | "fast" | "horizontal", frames)` in the console. It reports frame intervals and the time of each
scroll-driven render.
