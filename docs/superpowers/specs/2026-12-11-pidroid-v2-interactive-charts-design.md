# PiDroid v2: interactive charts (short design)

Status: approved by the owner 2026-12-12 ("Start with charts"); background work alongside Phase 7. Research with citations:
the controller's research notes (summarised here; upstream sources are named inline).

## Intent

The owner asked the agent for interactive charts. It drew a PNG with sliders and redrew the PNG on each submit.
The owner wants sliders that change the math behind a curve, **with no agent turn per slider change**.

## Facts that decide it

- A2UI v1.0 renderer functions bound with `@call` re-evaluate when the data they read changes. `a2ui_core` 0.10.0 and
  `a2ui_flutter` 0.6.0 (both the latest) support custom catalog functions and this reactive `@call` binding.
- No upstream A2UI catalog has a Flutter chart. Upstream's `VegaChart` needs a WebView and the Vega JS runtime, which
  does not fit PiDroid's trusted UI frame.
- `fl_chart` 1.3.2 is a widely used, MIT-licensed Flutter chart package.
- `math_expressions` has an uncapped factorial loop, so it is not safe on agent-written input.

## Approaches

- **A. One `Chart` component that evaluates formulas itself.** The smallest surface, but its math can't drive a
  readout (e.g. "peak = 3.2"), and every new idea needs new props.
- **B. Pure functions plus a plain `Chart` (chosen).** Two renderer functions, `evaluate(expr, vars)` and
  `sample(expr, vars, from, to, count)`, feed a `Chart` that only draws points. A `Slider` bound to `/a` moves the
  curve through `@call` with no agent turn. The same functions drive `Text` readouts, and `Chart` can also plot data
  the agent already has. This is how A2UI intends computed values to work.
- **C. Drawing primitives the agent composes.** Rejected: the model would draw axes and scales in tokens, which is
  slow and error-prone, and there is no accessibility story.
- **Later: agent functions** (`callAgentFunction` into code-mode JS) for math one formula can't express. Deferred
  until a real need shows.

## Design (controller's calls, each correctable by the owner)

1. A second catalog, PiDroid's own, next to the basic catalog. This is upstream's documented pattern, and ruling G3
   (one catalog) is revisited for it.
2. A hand-written, loop-free formula evaluator. Its capabilities:
   - numbers, variables, `+ - * / ^`, unary minus, parentheses;
   - `sin cos tan asin acos atan sqrt abs ln log exp min max floor ceil round`, `pi`, `e`;
   - `if(cond, a, b)` with comparisons;
   - radians, with `rad()` and `deg()` helpers.

   Its limits: a formula holds at most 200 characters; evaluation runs in bounded time and never loops; a result that
   is not a number becomes a gap in the curve, never an error that breaks the surface.
3. `Chart` kinds: every `fl_chart` type (owner, 2026-12-12): line, area (a line with a fill), scatter, bar, pie, radar,
   candlestick and gauge. Formula-driven `sample` fits line, area, scatter and bar; pie, radar, candlestick and gauge
   take data the agent supplies, which may be bound to the data model so sliders still work. A type that costs clearly
   more than about half a day is deferred. At most 4 series and 500 points per series. Axes scale automatically, and
   the agent may set `yMin`/`yMax`. Log axes (owner, 2026-12-12): `xScale`/`yScale` is `linear` (default) or `log` on
   the axis kinds; `fl_chart` has no log axis, so the chart plots log10 of the values, draws ticks at powers of 10
   labelled with the original values, and shows a value of 0 or less as a gap, which the table says.
4. Accessibility: a required `description`, an expandable table of the sampled values, and our own `Semantics`
   summary, because `fl_chart` has no chart semantics.
5. A pinned chart keeps whatever its pinned surface already keeps; no new behaviour. The agent sees slider values only
   when the user taps an `Event` button bound to those paths, as today.
6. Dependency: `fl_chart` (widely used; allowed by the CLAUDE.md dependency rule).
7. Tests:
   - evaluator unit tests, including hostile input: deep nesting, huge exponents, long formulas;
   - Flutter widget tests for the functions and `Chart`;
   - the JS catalog and the regenerated `a2ui` skill with one worked example;
   - one `ui` journey: dragging a slider changes a readout and the plotted curve, with no model request.

## Non-goals

Agent functions, animation, exporting a chart as an image.

## Size

About four days of work: the evaluator, the functions and `Chart`, then the catalog, the skill and the journey.
