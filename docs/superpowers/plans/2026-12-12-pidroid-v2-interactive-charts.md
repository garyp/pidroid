# Interactive charts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The agent draws charts whose curves follow sliders (the slider changes the math), with no agent turn per slider change.

**Architecture:** A second A2UI catalog (PiDroid charts) next to the basic one holds two pure renderer functions, `evaluate` and `sample`, and one `Chart` component. `sample(expr, vars, from, to, count)` is bound with `@call`, so a `Slider` bound to `/a` re-evaluates it by itself. A hand-written loop-free evaluator does the math. `Chart` only draws points it is given, with `fl_chart`, plus an accessible table and `Semantics`. The agent side (runtime-js) loads both catalogs, and the `a2ui` skill is regenerated with one worked example.

**Tech Stack:** Dart/Flutter (`a2ui_core` 0.10.0, `a2ui_flutter` 0.6.0, `fl_chart` 1.3.2), TypeScript runtime-js (`@a2ui/agent` 0.3.0, `@a2ui/web_core` 0.17.0).

**Spec:** `docs/superpowers/specs/2026-12-11-pidroid-v2-interactive-charts-design.md`. Research facts F1-F15: the controller's `charts-research.md`.

## Upstream check (2026-12-12, CLAUDE.md "check upstream")

Latest on pub.dev/npm today, equal to what is pinned: `a2ui_core` 0.10.0, `a2ui_flutter` 0.6.0, `@a2ui/agent` 0.3.0, `@a2ui/web_core` 0.17.0; `fl_chart` 1.3.2 (published 2026-11-27, MIT). Read and used:
- `a2ui_flutter-0.6.0/README.md` "Defining Custom Components": a catalog of its own, registered next to the basic one in `MessageProcessor(catalogs: [basicCatalog(), demoCatalog])`; the agent names it per component with `catalogId`.
- `a2ui_core-0.10.0/lib/src/core/catalog.dart` (`FunctionImplementation.execute` may return a value, Future or signal) and `resolution/data_context.dart` (`@call` recomputes when its `@path` arguments change).
- `@a2ui/agent` `src/inference-formats/express/compiler.js`, `catalogs.js`: with several catalogs Express emits `@catalogId` on every component and `catalogId` on every `@call`, and no `catalogId` on `createSurface` (`surfaceCatalogId` is undefined when more than one catalog is active). `a2ui_core` `processor.dart` (`_surfaceCatalog`): a surface with no default catalog needs a catalog name on every item.
- `fl_chart-1.3.2/lib/fl_chart.dart` exports `LineChart, BarChart, PieChart, ScatterChart, RadarChart, CandlestickChart, GaugeChart` (README lists the first six; `GaugeChart` is in CHANGELOG 1.3). No native log axis; no chart `Semantics` except in the pie renderer.

## Global Constraints

- Formula: at most 200 characters; bounded time, never loops; non-number result is a gap (`null` in `sample`, `NaN` from `evaluate`), never a thrown error from numeric domain. Radians; `rad()`/`deg()`; `if(cond, a, b)` with comparisons; `pi`, `e`; `+ - * / ^`, unary minus, parentheses; `sin cos tan asin acos atan sqrt abs ln log exp min max floor ceil round`.
- Chart: at most 4 series, at most 500 points per series; axes auto-scale; the agent may set `yMin`/`yMax`; `description` required; expandable table of the values; our own `Semantics` summary.
- Owner scope change 2026-12-12 (a): every `fl_chart` chart type: `line, area, scatter, bar, pie, radar, candlestick, gauge`; any type costing clearly more than about half a day is deferred and reported. (b) Log axes: `xScale`/`yScale` = `linear` (default) | `log`; log10 of the values is plotted, ticks at powers of 10 labelled with the original values, a value <= 0 is a gap and the table says so.
- Dependencies: `fl_chart` only. No new package (CLAUDE.md). No backwards-compat code (CLAUDE.md pre-release policy).
- Commits by explicit path; end with the two attribution lines; **no `git push` until the coordinator says PR #111 is merged** (owner, 2026-12-12). The run.cloud journey waits for that too (the commit goes in the APK name).
- Before Flutter or builds: `source /tmp/claude-0/-home-user-pidroid/0bbe75b9-d31e-5866-a2f7-f44b3bd9ae9f/scratchpad/env.sh`. After a runtime-js/src change: `npm run build && npm run build:conformance` in `runtime-js` and commit `runtime-js/dist`.

## Rulings the design left open

- R1 Catalog id `https://pidroid.dev/a2ui/v1_0/catalogs/charts/catalog.json`. `createSurface` keeps the basic catalog id (Rust requires it, `core/pidroid-core/src/surfaces.rs`), so `compileUi` normalises Express's multi-catalog output: sets `createSurface.catalogId` to basic, and drops `@catalogId`/`catalogId` equal to basic. Basic-only output is therefore byte-identical to today and the upstream e2e conformance and the Rust surface store stay untouched.
- R2 Static formula mistakes (syntax, unknown name, over 200 chars, wrong argument count, too deep) throw from `evaluate`/`sample` with an agent-readable message (`unknown name "foo"`); the chart then shows the standard "can't be shown" placeholder and the error goes back through the existing `<ui_error>` path. Numeric trouble (division by zero, sqrt of a negative, overflow) is a gap.
- R3 Data shapes (one `points` shape for all kinds): `series` is a list of `{label, points}`. line/area/scatter: `[x, y]`; bar: `[category, y]` (categories in first-seen order, bars grouped); pie: first series, `[label, value]`, at most 12 slices, values <= 0 skipped; radar: `[axisLabel, value]` (axes from the first series, 3 to 12); candlestick: first series, `[x, open, high, low, close]`; gauge: first series, first point `[value]`, range `yMin`..`yMax` (default 0..100). `y` may be `null` = gap.
- R4 The table shows at most 50 rows (evenly spaced when more) and says "Showing 50 of N".
- R5 Log axes apply to line, area, scatter (x and y), bar (y), candlestick (y); ignored elsewhere. `yMin`/`yMax` are original values; on a log axis a bound <= 0 is ignored.

## Review Focus

- A slider moved to an extreme (huge exponent, division by zero, `tan` pole): gap, no hang, no exception; tested in Tasks 1-2.
- An agent that sends 10000 points, 9 series, a 100 KB formula, or a nested formula 10000 deep: capped or refused, UI stays responsive; Tasks 1, 3.
- All points equal, a single point, all `null`, or an empty series: no divide-by-zero in axis scaling, readable summary; Task 3.
- Log axis with zeros, negatives or a range inside one decade: gaps, table says so, ticks still sensible; Task 3-4.
- A bound `@path` that is missing, a string, or null: treated as unknown name error (R2), not a crash; Task 2.

---

### Task 1: Formula evaluator (pure Dart)

**Files:** Create `ui/lib/charts/formula.dart`; Test `ui/test/charts/formula_test.dart`.

**Interfaces:**
- Produces: `class FormulaError implements Exception { final String message; }`; `class Formula { static const maxLength = 200; static const maxDepth = 32; static Formula parse(String source); double eval(Map<String, double> vars); }`; `Formula.cached(String source)` (small LRU, 64 entries).

- [ ] **Step 1: tests** `formula_test.dart`: `3+4*2` is 11; `2^3^2` is 512 (right-assoc); `-2^2` is -4; `sin(pi/2)` 1; `deg(pi)` 180; `rad(180)` pi; `if(x<0, -x, x)` with x=-3 is 3; `min(1,2,3)`; `a*sin(b*x)` with vars; `1/0` is infinity (caller makes the gap); `sqrt(-1)` NaN; `ln(e)` 1, `log(1000)` 3. Errors (`throwsA(FormulaError)` with message): `unknown name "foo"`, `2+`, `sin(1,2)` wrong arg count, 201-char formula, `((((...` nested 33 deep. Hostile: `9^9^9^9` returns infinity fast; `"(" * 10000` rejected without a stack overflow (depth check happens while parsing, not after); a 200-char formula evaluated 500 times under 50 ms.
- [ ] **Step 2:** run `flutter test test/charts/formula_test.dart`; expect FAIL (no file).
- [ ] **Step 3:** implement tokenizer plus precedence-climbing parser to an immutable node tree; `eval` is a recursive walk with no loops over data (only over the tree). Names resolve at eval from `vars`, then constants `pi`, `e`; function table is a const map name -> (arity range, closure). `if` takes a comparison (`< <= > >= == !=`) as its first argument only. Depth counter increments on `(` and function call and unary minus.
- [ ] **Step 4:** run the test; expect PASS.
- [ ] **Step 5:** commit `ui/lib/charts/formula.dart ui/test/charts/formula_test.dart`.

### Task 2: The `evaluate` and `sample` functions

**Files:** Create `ui/lib/charts/chart_functions.dart`; Test `ui/test/charts/chart_functions_test.dart`.

**Interfaces:**
- Consumes: Task 1 `Formula`.
- Produces: `List<FunctionImplementation> chartFunctions()` holding `evaluate(expr: string, vars: object) -> number` and `sample(expr, vars, from: number, to: number, count: number) -> List<List<Object?>>`; `sample` returns `[[x, y], ...]` with `y == null` for a non-finite result; `count` clamped to 2..500 (more is refused with `FormulaError`-style message "count is at most 500"); `x` is a reserved variable (`vars` may not define it). Both `FunctionImplementation`s are built like upstream's `BasicFunction` (`a2ui_flutter-0.6.0`/`a2ui_core` `basic_catalog/function_support.dart`).

- [ ] **Step 1: tests.** `execute` direct: `evaluate("a*2", {a: 3})` = 6; `sample("x^2", {}, 0, 2, 3)` = `[[0,0],[1,1],[2,4]]`; `sample("1/x", {}, -1, 1, 3)` has `null` at x=0; missing var `evaluate("a", {})` throws with `unknown name "a"`; string-valued var throws; `count: 1000` refused. Reactive: a `MessageProcessor` with a test catalog (this task's functions) and a surface whose `Text.text` is `{"@call":"evaluate","args":{"expr":"a*2","vars":{"a":{"@path":"/a"}}}}`; update `/a` and expect the resolved text to change (F2).
- [ ] **Step 2:** run; FAIL.
- [ ] **Step 3:** implement; arguments arrive resolved (maps/numbers); coerce `num` to double.
- [ ] **Step 4:** run; PASS.
- [ ] **Step 5:** commit both files.

### Task 3: Chart spec (parse, caps, scales, table, summary), pure Dart

**Files:** Create `ui/lib/charts/chart_spec.dart`; Test `ui/test/charts/chart_spec_test.dart`.

**Interfaces:**
- Produces: `enum ChartKind { line, area, scatter, bar, pie, radar, candlestick, gauge }`; `enum AxisScale { linear, log }`; `class ChartSpec { ChartKind kind; String description; String? xLabel, yLabel; AxisScale xScale, yScale; double? yMin, yMax; List<ChartSeries> series; List<String> notes }` with `static ChartSpec? parse(Map<String, Object?> props)` (null when `kind`/`description` missing or unusable: the builder then shows the placeholder); `class ChartSeries { String label; List<List<Object?>> points }`. Pure helpers: `AxisRange autoRange(Iterable<double>, {double? min, double? max, AxisScale})` (never a zero-width range), `double logValue(double v)` (null for <= 0), `List<double> logTicks(double min, double max)` (powers of 10), `String summary(ChartSpec)`, `List<TableRow> tableRows(ChartSpec)` (R4, gap reasons: "no value" and "no value (not positive on a log axis)").

- [ ] **Step 1: tests.** Caps: 9 series becomes 4, 10000 points becomes 500 (`notes` says so), pie 20 slices becomes 12. Axis: all-equal y gives a range of non-zero width; single point; all null gives `AxisRange` empty and summary "no data". `yMin`/`yMax` override; log: `logTicks(0.5, 5000)` = 0.1,1,10,100,1000,10000 as exponents -1..4; `0` and `-3` are gaps with the table reason; range inside one decade still yields two ticks. `summary` for the worked example: "Sine wave. Line chart, 1 series: y. x from 0 to 6.28, y from -3 to 3." Table: 200 points yields 50 rows and "Showing 50 of 200". Bad shapes (`points` not a list, a row of wrong length, a string where a number is wanted) are dropped as gaps, never thrown.
- [ ] **Step 2:** run; FAIL. **Step 3:** implement. **Step 4:** run; PASS. **Step 5:** commit.

### Task 4: `Chart` widget for line, area, scatter, bar (with log axes)

**Files:** Create `ui/lib/charts/chart_view.dart`; Test `ui/test/charts/chart_view_test.dart`.

**Interfaces:**
- Consumes: Task 3 `ChartSpec`.
- Produces: `class ChartView extends StatelessWidget { const ChartView({required ChartSpec spec, double height = 240}); }`: a `Semantics(label: summary(spec), image: true)` wrapping an `ExcludeSemantics` `fl_chart` (`LineChart` for line/area (area = `belowBarData` fill)/ `ScatterChart` / `BarChart`), axis titles from `xLabel`/`yLabel`, and under it an `ExpansionTile` titled "Show values" whose child is the Task 3 table. Series colours come from the theme (`colorScheme.primary`, `secondary`, `tertiary`, `error`). Touch tooltips off (a slider drag must not fight the chart). Animation duration `Duration.zero` so a drag redraws at once.

- [ ] **Step 1: widget tests.** Each of the four kinds pumps with a spec and finds `LineChart`/`ScatterChart`/`BarChart`; area has a non-empty `belowBarData`; `tester.getSemantics(find.byType(ChartView))` label equals the summary; tapping "Show values" reveals the rows; a `null` y yields a `FlSpot.nullSpot` and a gap row; log y: the `LineChartData` spots hold log10 values and the left title widgets for index 0 and 1 read the original values `1` and `10`; ≤ 0 values appear as null spots. Re-pumping with a changed spec updates the spots (no animation wait).
- [ ] **Step 2:** FAIL. **Step 3:** implement; shared axis helpers for titles (`getTitlesWidget` formats 10^v with `NumberFormat.compact` from `intl`). **Step 4:** PASS. **Step 5:** commit.

### Task 5: Pie, radar, candlestick, gauge

**Files:** Modify `ui/lib/charts/chart_view.dart`; Test `ui/test/charts/chart_view_kinds_test.dart`.

- [ ] **Step 1: tests per kind** (one commit each): pie finds `PieChart` with N sections, values <= 0 skipped, titles show the label; radar finds `RadarChart` with up to 4 data sets and one tick per axis, axis labels via `getTitle`; candlestick finds `CandlestickChart` with a `CandlestickSpot` per row, log y works, a row with high < low is a gap; gauge finds `GaugeChart` with one ring, the value clamped into `yMin..yMax` and a needle pointer. Each: the summary and table rows are meaningful ("Slice 1: Rent 1200 (60%)", "Open 10, high 12, low 9, close 11").
- [ ] **Step 2:** FAIL. **Step 3:** implement; use `fl_chart` defaults and the Task 4 colours. If one kind clearly costs more than about half a day (gauge is the likeliest: new in 1.3, little documentation), drop it from `ChartKind`, say so in the report and the design.
- [ ] **Step 4:** PASS. **Step 5:** commit per kind.

### Task 6: The Dart charts catalog and its registration

**Files:** Create `ui/lib/charts/charts_catalog.dart`; Modify `ui/lib/home/surface_view.dart` (catalogs list), `ui/pubspec.yaml`/`pubspec.lock` (already has `fl_chart: 1.3.2`; commit them here); Test `ui/test/charts/charts_catalog_test.dart`.

**Interfaces:**
- Produces: `const chartsCatalogId = 'https://pidroid.dev/a2ui/v1_0/catalogs/charts/catalog.json'`; `CatalogImplementation chartsCatalog()` with the `Chart` `ComponentImplementation` (schema with `kind`, `series`, `description`, `xLabel`, `yLabel`, `xScale`, `yScale`, `yMin`, `yMax`, `height`, built with `CommonSchemasV1` as in upstream's README) and `chartFunctions()`. `SurfaceView._load` passes `[pidroidCatalog(...), chartsCatalog()]`.

- [ ] **Step 1: tests.** A surface message list with `createSurface` (basic catalog id), a `Slider` bound to `/a` (basic), a `Text` readout and a `Chart` (`@catalogId` charts) whose `series` is `{"@call":"sample","catalogId": chartsCatalogId,"args":{...}}`: pump `SurfaceView`, find the `ChartView`, drag the slider, expect the chart's `LineChart` spots changed and the readout changed, and the fake gateway/outbound saw no message. Also a stored surface (`UiSurface` replay) with the same components renders. A malformed formula shows the "can't be shown" placeholder, no exception.
- [ ] **Step 2:** FAIL. **Step 3:** implement; keep `props.value('series')` (resolved `@call` result) as the input of `ChartSpec.parse`. If a2ui_flutter's `ComponentProps` lacks a list accessor use `props.list`. **Step 4:** PASS (also run `flutter test test/catalog_test.dart test/home_test.dart test/inline_surface_test.dart`). **Step 5:** commit.

### Task 7: JS side: second catalog, runtime, compile normalisation, skill

**Files:** Modify `runtime-js/src/builtins/a2ui/catalog.ts` (add `chartsCatalog()`: `new Catalog(id, '1.0', [ChartApi], [EvaluateApi, SampleApi], {...})` from `@a2ui/web_core`, zod schemas mirroring Task 6, PiDroid instructions with limits), `compile.ts` (load both documents, pass both to `A2uiGenerator`, `supportedCatalogIds` both, normalise per R1), `skill.ts` (core skill over both catalogs; the charts catalog's reference as `charts.md`; `SKILL.md` lists it), `build.mjs` (write `dist/a2ui-charts-catalog.json`), `src/builtins/a2ui/index.ts` if it names the catalog. Tests `runtime-js/test/a2ui.test.mjs`, `ui/test/catalog_test.dart` (renderer vs charts document: component and function names equal). Rebuild `runtime-js/dist`.

- [ ] **Step 1: tests (`a2ui.test.mjs`).** `compileUi` of the worked example (a `Slider`, a `Text` readout, a `Chart` with `sample`) yields `createSurface.catalogId` = basic, the `Chart` component with `@catalogId` = charts id, the `@call` with `catalogId` = charts id, and no `@catalogId` on basic components; every upstream e2e scenario still compiles to the same wire (existing `e2e_express_compiles` stays green); `render_ui` rejects `kind: "donut"`, 5 series, a missing `description`; the skill lists `Chart` in `charts.md`, includes the worked example, and `skill_matches_renderer_catalog` is extended to both catalogs; `runtime_catalog_matches_pidroid_catalog` covers both.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `npm run build && npm run build:conformance && npm test` PASS; `flutter test test/catalog_test.dart` PASS.
- [ ] **Step 5:** commit sources and `runtime-js/dist`.
- Worked example for the skill (one only): sine with sliders `/a` amplitude and `/b` frequency, `Text` readout `formatString("Peak ${...}")` using `evaluate`, `Chart(kind="line", series=[{label:"y", points: sample("a*sin(b*x)", {a: $/a, b: $/b}, 0, 6.28, 200)}], description=..., xLabel="x", yLabel="y")`.

### Task 8: Journey, docs, phase-end checks

**Files:** Modify `ui/integration_test/app_test.dart` (new test `chart_slider_live`), `ui/integration_test/shards.txt` (one line `<seconds> chart_slider_live`), `docs/testing/user-journeys.md` (journey text, next free J number), design doc item 3 (all chart kinds, log axes; done in the first commit).

- [ ] **Step 1:** write the journey with the fake provider fixtures other journeys use (`render_ui_inline_and_pin` as the pattern): the model answers once with the worked example; the test drags the slider and expects the readout text to change and the chart's semantics label (it carries the y range) to change, and the provider request counter unchanged.
- [ ] **Step 2:** run the focused Flutter tests: `flutter test test/charts test/catalog_test.dart`; `flutter analyze`.
- [ ] **Step 3:** (held until the coordinator releases pushing) build the APK, upload with the `runcloud` CLI, `UI_ONLY=chart_slider_live scripts/emulator-selftest.sh ui`, stop every emulator, `runcloud android list --json` prints `[]`.
- [ ] **Step 4:** commit.

## Self-review

Spec coverage: second catalog T6-7; evaluator T1; functions T2; kinds, limits, yMin/yMax T3-5; accessible table and Semantics T3-4; JS catalog and skill T7; journey T8; scope changes (all kinds, log axes) T3-5 and the design edit. Names are consistent across tasks (`ChartSpec`, `ChartView`, `chartsCatalog`, `chartFunctions`). Size: about 4 days plus half a day per extra kind.
