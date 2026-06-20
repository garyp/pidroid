# Upstream UI Compatibility, Tool Renderers & TUI Patterns: Design Spec

**Status:** Proposed. Ready for review.

**Date:** 2026-06-20

**Author context:** Arose from PR review questions about how PiDroid's extension UI
relates to upstream Pi's. The compatibility *facts* are documented in
[`docs/agent/ui/upstream-compat.md`](../../agent/ui/upstream-compat.md); this spec
covers the *design decisions and proposed work*. Code changes are for a later
agent. Related: [`2026-06-07-a2ui-agent-docs-and-delivery-design.md`](2026-06-07-a2ui-agent-docs-and-delivery-design.md)
(`display_ui`), [`decisions/2026-06-07-a2ui-custom-components-own-catalog.md`](../decisions/2026-06-07-a2ui-custom-components-own-catalog.md).

---

## Goals

1. Stop **silently shadowing** upstream `ExtensionAPI` methods with incompatible
   signatures; make the PiDroid-specific surface API discoverable and clearly
   separate from the upstream API.
2. Give message/tool renderers the render-time context upstream provides —
   specifically an **expand/collapse** signal (`options.expanded`).
3. Support **tool custom rendering** (`renderCall`/`renderResult` equivalents).
4. Provide the **TUI common patterns** as native A2UI widgets with a similar
   high-level API.
5. Set a clear, honest **boundary** on how much upstream TUI we emulate.

## Non-goals

- Porting the `@earendil-works/pi-tui` `Component` runtime (`render(width):
  string[]` + raw `handleInput`). See [Part A](#part-a--feasibility-how-much-upstream-tui-can-we-support).
- Supporting custom editors / autocomplete / raw terminal input.

---

## Part A — Feasibility: how much upstream TUI *can* we support?

**Question (review Q4):** can we support the full upstream `ctx.ui` + TUI API by
implementing it in terms of A2UI primitives and PiDroid widgets?

**Answer: the high-level *semantics* and *patterns* — yes; arbitrary upstream TUI
`Component`s verbatim — no, and we shouldn't.** Reasoning:

A pi-tui `Component` is `render(width: number): string[]` + `handleInput?(data:
string)`. Two halves, very different difficulty:

- **Rendering `string[]`** → bridgeable. Lines can be drawn as A2UI `Text`
  components in a monospace block. The string-array forms of `setWidget`/
  `setHeader`/`setFooter` (and read-only display components) can therefore be made
  to "just work."
- **`handleInput(data)`** → fundamentally mismatched. It expects a **raw key
  stream** (arrows, enter, escape, `ctrl+c`, Kitty key-release, IME cursor
  markers). PiDroid is a touch GUI: there is no such stream, and synthesizing keys
  from taps would produce a terminal-emulator-in-a-phone UX — the opposite of
  PiDroid's reason to exist (native mobile UI). Components like `SelectList`,
  `Editor`, `BorderedLoader`, `snake.ts` are interactive via `handleInput` and
  cannot be hosted natively without re-implementation.

**Strategy (recommended):**

1. **Bridge the cheap subset:** accept upstream **`string[]`** content for
   `setWidget`/`setHeader`/`setFooter` (PiDroid already accepts `string[]` for
   `setWidget`) and render it as text. This makes read-only display widgets from
   upstream extensions portable.
2. **Re-implement the patterns natively** (Part D) rather than running upstream
   interactive `Component`s. Same high-level capability, native touch UX.
3. **Don't** attempt a general pi-tui runtime or `handleInput` shim. Document it as
   out of scope ([upstream-compat.md](../../agent/ui/upstream-compat.md)).

This keeps PiDroid honest: an upstream extension that only uses scalar `ctx.ui`
methods + string widgets works; one that ships interactive TUI `Component`s needs a
PiDroid-native path (the patterns).

---

## Part B — Namespacing: stop shadowing the upstream API

**Question (review Q6):** should PiDroid put its custom methods in their own
namespace (e.g. `pi.a2ui.registerMessageRenderer()`) and leave upstream
`pi.registerMessageRenderer()` as-is?

**Yes — recommended.** Today PiDroid:

- **Shadows** `pi.registerMessageRenderer` (upstream: `(message, options, theme) =>
  Component`) with an incompatible `(message, surface) => Widget`. An upstream
  renderer silently won't work.
- Adds **`pi.ui`** — which does **not** exist upstream and is easily confused with
  the upstream-named **`ctx.ui`**. PiDroid's `pi.ui` is a *builders* namespace
  (tree builders + `history()` + `registerCompactableType`); upstream `ctx.ui` is
  the *interaction* context. Two different things sharing the name "ui".

This violates the repo's type-composition principle ("we want compile-time errors
on upstream drift, not silent wire-shape divergence", AGENTS.md). Proposal:

1. **Introduce `pi.a2ui`** as the home for PiDroid's surface/widget API:
   - `pi.a2ui.registerMessageRenderer(customType, (message, surface, options) =>
     Widget)` (note: gains `options`, Part C).
   - `pi.a2ui.builders` (or keep them as named exports of `@pidroid/widgets`; the
     `pi.a2ui` copy is for CJS extensions that cannot `import`).
   - `pi.a2ui.registerCompactableType(...)`, `pi.a2ui.history()`.
2. **Decide upstream `pi.registerMessageRenderer`'s behavior.** Options:
   - **(B1, recommended)** Keep it present but **throw a clear error** when called:
     *"PiDroid renders A2UI, not TUI Components — use `pi.a2ui.registerMessageRenderer`."*
     A return-type bridge is not viable (Component vs Widget are incompatible).
   - **(B2)** Detect the return value: if it looks like a `Widget`, route to A2UI;
     otherwise throw. More magic, less clear. Not recommended.
3. **Deprecate `pi.ui`** in favor of `pi.a2ui` (alias during a transition, then
   remove). This removes the `pi.ui` vs `ctx.ui` confusion.
4. **Keep `ctx.ui`** under its upstream name (it *is* the upstream interaction
   context) and keep implementing the portable subset there
   ([compat table](../../agent/ui/upstream-compat.md#ctxui--method-by-method)).
   Where factory shapes differ (Part A), document it; the string-array forms stay
   upstream-compatible.

**Why not just make `registerMessageRenderer` compatible?** The return types are
irreconcilable (terminal `Component` vs A2UI `Widget`). A shared name with
divergent return types is the worst case — better an explicit separate namespace.

**Docs impact:** `extension-ui.md`, `reference.md`, `in-chat-ui.md` currently
document `pi.registerMessageRenderer` / `pi.ui`. They must be updated to
`pi.a2ui.*` if this is accepted. (Flagged, not yet done — pending the decision.)

---

## Part C — Render-time options for renderers (the `expanded` gap)

**Question (review Q2):** why does PiDroid's `registerMessageRenderer` drop
`options`, and shouldn't renderers know e.g. `options.expanded`?

Correct — it's a genuine gap. Upstream re-invokes a renderer with
`MessageRenderOptions { expanded }` when the user expands/collapses the row, so the
renderer can show summary-vs-detail. PiDroid's renderer runs **once** to build a
`Surface` and has no expand/collapse signal. Design:

1. **Add an expand/collapse affordance** for in-chat custom surfaces in the
   renderer (a host-level "expand" control on the surface frame, mirroring
   upstream's tool/message expansion).
2. **Deliver the state to the widget.** Two viable shapes:
   - **(C1, recommended)** Pass `options` into the factory:
     `(message, surface, options: { expanded: boolean }) => Widget`, and add an
     `onOptionsChanged?(options)` to the `Widget` interface so the widget can
     re-render the surface (via `setComponents`/`setData`) on toggle — no full
     re-materialize.
   - **(C2)** Surface the expanded flag as a reserved **data-model path**
     (e.g. `/$expanded`) the host writes; widgets `bind()` to it. Pure-A2UI, no
     interface change, but leaks a host concept into the data model.
3. Recommend **C1**: explicit and matches upstream's mental model. Wire the toggle
   through the existing `surface_action`/event path
   ([Q5/protocol](#part-f--protocol-note-review-q5)).

This also feeds Part E (tool renderers get the same `expanded`/`isPartial`).

---

## Part D — TUI common patterns (review Q8)

Upstream's [`tui.md` § Common Patterns](../../../node_modules/@earendil-works/pi-coding-agent/docs/tui.md)
lists the canonical patterns. Provide each natively, **preferably with a similar
high-level API** (a prebuilt widget in `@pidroid/widgets` and/or a `ctx.ui`
convenience), rather than the upstream `Component` class.

| # | Upstream pattern | Today | Plan |
|---|---|---|---|
| 1 | Selection dialog (`SelectList`) | ⚠️ `ctx.ui.select` | **Create `SelectListWidget`** + richer `ctx.ui.select` |
| 2 | Async + cancel (`BorderedLoader`) | ❌ | **Create `LoaderWidget`** (overlay) |
| 3 | Settings/toggles (`SettingsList`) | ❌ | **Create `SettingsWidget`** |
| 4 | Persistent status (`setStatus`) | ✅ | none |
| 4b | Working indicator (`setWorkingIndicator`) | 🚫 | **Map to PiDroid streaming UI** or document as unsupported |
| 5 | Widgets above/below editor (`setWidget`) | ✅/⚠️ | bridge `string[]` (Part A); document factory diff |
| 6 | Custom footer (`setFooter`) | ⚠️ | bridge `string[]`; document factory diff |
| 7 | Custom editor (`setEditorComponent`) | ❌ | **Out of scope** (recommend against) |

### D1 — `SelectListWidget` (Pattern 1)

Rich single/multi select with per-item description, scrolling, optional fuzzy
search — upstream's `SelectList`/`SettingsList` cover 90% of cases, so this is the
highest-value addition.

- Composition: `Column` › title `Text` + `List` over `/items` with an item template
  (`Row` of label/description `Text` + a select `Button` or `CheckBox` for
  multi). Selection routes via `Button` action → resolves the overlay / returns.
- API (similar to upstream `SelectItem`):
  ```ts
  new SelectListWidget({
    title: string,
    items: { value: string; label: string; description?: string }[],
    multiple?: boolean,
    enableSearch?: boolean,
    onSelect?: (value: string | string[]) => void,
  })
  ```
- Convenience: extend `ctx.ui.select(title, options, opts?)` to accept rich items so
  simple cases stay one call (upstream-shaped where possible).

### D2 — `LoaderWidget` (Pattern 2: async + cancel)

Spinner/progress + cancel, for cancellable long operations. Returns a promise; an
`AbortSignal` for the work.

- Composition: `Card` › `Row`(`Icon` spinner or `ProgressBar`) + message `Text` +
  Cancel `Button`. Indeterminate uses an animated icon/`ProgressBar`; determinate
  uses `ProgressWidget.advance()`.
- API (mirrors `BorderedLoader`'s ergonomics):
  ```ts
  const result = await ctx.ui.loader<T>("Fetching…", async (signal) => fetchData(signal));
  // Cancel → rejects/resolves null; signal aborts the work
  ```
  Implemented as an overlay (`ctx.ui.custom`) wrapping `LoaderWidget`.

### D3 — `SettingsWidget` (Pattern 3: toggles)

Multiple labeled settings each cycling through values.

- Composition: `List` over `/items`; item template = label `Text` + `ChoicePicker`
  (`mutuallyExclusive`) or `CheckBox` for on/off; `autoCommit` to report changes.
- API (mirrors `SettingItem`):
  ```ts
  new SettingsWidget({
    title: string,
    items: { id: string; label: string; currentValue: string; values: string[] }[],
    onChange?: (id: string, value: string) => void,
    onClose?: () => void,
  })
  ```

### D4 — Working indicator (Pattern 4b)

Upstream `setWorkingIndicator` customizes the inline spinner during streaming. In
PiDroid the streaming indicator is host chrome. Options: (a) map a *simplified*
form (custom label/visibility) onto PiDroid's streaming status, or (b) keep it a
documented no-op. Recommend (a) **label/visibility only** — frame-array animation
is terminal-specific and low value on mobile.

### Delivery

New widgets go in `@pidroid/widgets` (`src/agent/widgets/`), matching the existing
`ChecklistWidget`/`FormWidget`/`ProgressWidget` style, and are exercised by the
`display_ui` tool and by extensions. New `ctx.ui` conveniences (`loader`, richer
`select`) go in `piUIContext` (`src/agent/pi-rpc-server.ts`).

---

## Part E — Tool custom renderers (review Q7)

**Today: ❌.** Tool calls/results render with PiDroid's built-in display; upstream's
`renderCall`/`renderResult` are ignored. Support a surface-based equivalent,
analogous to message renderers.

Design:

1. **Registration via `ToolDefinition`.** Accept PiDroid-flavored renderer hooks
   on the tool def (since the upstream ones return `Component`, name them distinctly
   or namespace under the tool def, e.g. `a2uiRenderCall` / `a2uiRenderResult`, to
   avoid the same shadowing problem as Part B):
   ```ts
   a2uiRenderResult?: (result, options: { expanded; isPartial }, surface: Surface, ctx) => void;
   a2uiRenderCall?:   (args,   surface: Surface, ctx) => void;
   ```
2. **Wire through tool execution.** `pi-rpc-server.ts` already emits
   `tool_execution_start/update/end`. On those, materialize a surface anchored to
   the tool row and invoke the tool's renderer, passing `expanded`/`isPartial`
   (Part C machinery, shared). Re-invoke on expand toggle and on partial updates.
3. **Context.** Provide a PiDroid `ToolRenderContext` analogue (`toolCallId`,
   `args`, `isError`, `isPartial`, `expanded`, `invalidate()`), minus
   terminal-only fields (`showImages`, `lastComponent` as a TUI component).
4. **Fallback** unchanged: no renderer → current built-in display.

Scope note: this depends on Part C (the `expanded` plumbing) landing first.

---

## Part F — Protocol note (review Q5)

For the record (informs Parts C/E): PiDroid does **not** use upstream Pi's `rpc`
mode (the stdin/stdout JSONL subprocess integration in
[`docs/rpc.md`](../../../node_modules/@earendil-works/pi-coding-agent/docs/rpc.md)).
PiDroid **embeds** `AgentSessionRuntime` in a Web Worker and talks to the renderer
over its own typed `MessageChannel` protocol — "Pi RPC" (`src/pi-rpc/types.ts`),
a PiDroid-internal name. A2UI surface ops travel as `surface_op` events
(worker→main) and `surface_action`/`surface_error` commands (main→worker). The
expand toggle (Part C) and tool-render events (Part E) extend this same protocol;
they are not part of any upstream wire format.

---

## File map

| File | Action | For |
|---|---|---|
| `src/agent/extension-host.ts` | Modify | Introduce `pi.a2ui`; guard/throw on upstream `pi.registerMessageRenderer`; deprecate `pi.ui` (Part B) |
| `src/agent/widgets/widget.ts` | Modify | `Widget.onOptionsChanged?`; renderer factory gains `options` (Part C1) |
| `src/agent/widgets/surface-runtime.ts` | Modify | Pass `options`/expand state into renderers; re-render on toggle (Part C) |
| `src/agent/pi-rpc-server.ts` | Modify | Expand toggle routing; `ctx.ui.loader`, richer `select`; bridge `string[]` widgets/header/footer (Parts A,C,D); tool-render hooks (Part E) |
| `src/pi-rpc/types.ts` | Modify | Surface-expand command/event; tool-render surface events (Parts C,E) |
| `src/agent/widgets/select-list-widget.ts` | **Create** | `SelectListWidget` (D1) |
| `src/agent/widgets/loader-widget.ts` | **Create** | `LoaderWidget` (D2) |
| `src/agent/widgets/settings-widget.ts` | **Create** | `SettingsWidget` (D3) |
| `src/agent/widgets/index.ts` | Modify | Export new widgets |
| `docs/agent/ui/*.md` | Modify | Re-document `pi.a2ui.*`; add new widgets + patterns; update `upstream-compat.md` statuses as items land |

## Test plan (per `AGENTS.md` three-layer policy)

- **Unit:** each new widget builds the expected tree + routes actions (mock surface,
  as `a2ui-*-widget.test.ts`); `pi.a2ui` exposed and upstream `registerMessageRenderer`
  throws the guidance error; renderer receives `options.expanded` and
  `onOptionsChanged` fires on toggle; `string[]` widget bridge renders text.
- **Playwright E2E:** SelectList/Settings/Loader round-trip in a real browser;
  expand/collapse toggles a custom surface; a tool with `a2uiRenderResult` renders
  inline and updates on partial/expand.
- **Android emulator (mandatory):** touches `src/agent/**`, `src/pi-rpc/**`,
  `src/agent/pi-rpc-server.ts` → per AGENTS.md run `npm run test:android`. Verify
  surface-expand and tool-render events over real Pi RPC / MessagePort. **No
  emulator in the authoring session; the implementing agent must run it.**
- **Journey:** tool-render surface created → updated across turns (partial→final) →
  expanded → rebuilt after worker restart.

## Open questions

1. **Part B rollout:** alias `pi.ui` → `pi.a2ui` for a deprecation window, or
   hard-switch? Affects whether the existing UI docs change immediately.
2. **Working indicator (D4):** simplified label/visibility mapping, or documented
   no-op?
3. **Tool-render naming:** `a2uiRenderResult`/`a2uiRenderCall` on `ToolDefinition`,
   vs a nested `a2ui: { renderResult, renderCall }` block, to keep the upstream
   `renderResult` name free for a future bridge.
4. **`sendMessage` parity:** should PiDroid's `sendMessage` match upstream's
   `options` (`triggerTurn`, `deliverAs: "nextTurn"`) and `Promise<void>` return?
