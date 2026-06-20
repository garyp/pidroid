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
6. **Keep the agent worker and renderer independent**, on a path toward extracting
   the agent worker as a standalone Pi-based library (host app supplies renderer +
   LLM). This motivates aligning the agent↔renderer boundary with upstream RPC and
   extending it for A2UI ([Part F](#part-f--protocol-direction-align-with-and-extend-upstream-rpc-review-q5)).

> **Storage-refactor check (main as of `c3f0b51`).** Verified this spec's analysis
> against the storage/asset refactor merged to main: `opfs-resource-loader.ts` is
> **unchanged** (the CJS `new Function` loader at line 130 stands → Q1/F-options
> hold). The asset refactor removed `asset_serving.rs` and moved WASM to
> `public/wasm` for same-origin serving, but the **mount registry** in `lib.rs`
> still registers `/assets/pi-coding-agent` via `BundledResourcesDriver` — so the
> companion spec's doc-bundling (a `/assets/pidroid` mount) is unaffected and, if
> anything, reinforced. Note: agent-readable files must be on a Read-reachable
> **mount**, not `public/` (which is HTTP-only), so the mount approach remains
> correct.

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
on upstream drift, not silent wire-shape divergence", AGENTS.md). **The app is not
live, so this is a hard switch — no aliases or deprecation window.** Proposal:

1. **Introduce `pi.a2ui`** as the home for PiDroid's surface/widget API:
   - `pi.a2ui.registerMessageRenderer(customType, (message, options, surface) =>
     Widget)` (gains `options` as the **2nd** arg, mirroring upstream's
     `(message, options, …)` order — Part C).
   - `pi.a2ui.registerCompactableType(...)`, `pi.a2ui.history()`.
   - **Builders** (`Text`, `Row`, …): see [Extension module format](#extension-module-format-the-real-driver-of-builders-on-pi) — whether they need to live on `pi.a2ui` depends on how runtime extensions are loaded, not on ESM/CJS preference.
2. **Replace upstream `pi.registerMessageRenderer` with a hard throw.** Calling it
   raises a clear error: *"PiDroid renders A2UI, not TUI Components — use
   `pi.a2ui.registerMessageRenderer`."* A return-type bridge is not viable
   (`Component` vs `Widget` are incompatible), and we are not keeping a
   compatibility shim.
3. **Remove `pi.ui`** outright (no alias) in favor of `pi.a2ui`. This removes the
   `pi.ui` vs `ctx.ui` confusion.
4. **Keep `ctx.ui`** under its upstream name (it *is* the upstream interaction
   context) and keep implementing the portable subset there
   ([compat table](../../agent/ui/upstream-compat.md#ctxui--method-by-method)).
   Where factory shapes differ (Part A), document it; the string-array forms stay
   upstream-compatible.

**Why not just make `registerMessageRenderer` compatible?** The return types are
irreconcilable (terminal `Component` vs A2UI `Widget`). A shared name with
divergent return types is the worst case — better an explicit separate namespace.

### Extension module format (the real driver of "builders on `pi`")

The review asked whether PiDroid needs to support **CJS** extensions, or can focus
on modern **ESM**. Findings clarify the premise:

- **Upstream has no CJS convention.** Pi loads extensions with
  [jiti](https://github.com/unjs/jiti) and documents only ESM/TS (`export default
  function (pi) {…}`, `import` from `@earendil-works/*`). CJS is *not* widespread
  upstream — so there is no community reason to support it.
- **But PiDroid's own loader is currently CJS.** jiti doesn't work in the WebView
  (`src/stubs/jiti-static.ts` throws), so runtime-loaded user extensions from OPFS
  (`${root}/extensions/*.js`) are evaluated as **CommonJS** via
  `new Function("module", "exports", source)` (`src/agent/opfs-resource-loader.ts`).
  Such extensions are **not** part of the Vite build, so they cannot resolve the
  build-time `@pidroid/widgets` alias **and** cannot use ESM `import`. That — not
  the upstream community — is the actual reason builders are exposed on the `pi`
  object today.

So the real decision is about **runtime extension loading**, and ESM/CJS is a
consequence of it:

- **(F1) Keep runtime user extensions as CJS-`new Function`** → builders **must**
  stay on `pi.a2ui` (those extensions can neither `import` nor resolve the alias).
- **(F2) Only support build-time-bundled extensions** (the `src/extensions-default/*`
  set, anything compiled into the Vite build) → builders can be **dropped** from
  the API; everyone `import`s from `@pidroid/widgets`. Cleanest API, but no
  user-installed extensions.
- **(F3, recommended for "modern ESM") Move runtime loading to ESM** via blob/data
  `import()` with a runtime-resolvable `@pidroid/widgets` (an import map or a
  virtual module exposing the bundled widgets). Then user extensions use real
  `import`, and `pi.a2ui` carries **only** runtime-instance methods
  (`registerMessageRenderer`, `registerCompactableType`, `history`) — no builders.

**Recommendation:** target **F3** to match the "modern ESM" preference and get the
cleanest `pi.a2ui` (no duplicated builders). It is more work than F1 (needs WebView
ESM module loading + import resolution), so if user-installed extensions are not a
near-term priority, **F2** is the minimal path and still lets us drop builders from
the API. Either way, **do not** keep the CJS-`new Function` path just to preserve
builders-on-`pi`. This is the one decision in this spec that needs an explicit
call — see [Open questions](#open-questions).

**Docs impact:** `extension-ui.md`, `reference.md`, `in-chat-ui.md` document
`pi.registerMessageRenderer` / `pi.ui`. They will be rewritten to `pi.a2ui.*`
(hard switch) when this lands. (Flagged, not yet done.)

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
   - **(C1, recommended)** Pass `options` as the **2nd** factory arg, mirroring
     upstream's `(message, options, …)` order:
     `(message, options: { expanded: boolean }, surface) => Widget`, and add an
     `onOptionsChanged?(options)` to the `Widget` interface so the widget can
     re-render the surface (via `setComponents`/`setData`) on toggle — no full
     re-materialize. (PiDroid adds `surface` after the upstream args rather than
     reordering them.)
   - **(C2)** Surface the expanded flag as a reserved **data-model path**
     (e.g. `/$expanded`) the host writes; widgets `bind()` to it. Pure-A2UI, no
     interface change, but leaks a host concept into the data model.
3. Recommend **C1**: explicit and matches upstream's mental model. Wire the toggle
   through the existing `surface_action`/event path
   ([Part F](#part-f--protocol-direction-align-with-and-extend-upstream-rpc-review-q5)).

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

## Part F — Protocol direction: align with and extend upstream RPC (review Q5)

**Question:** why a custom protocol — can't we reuse upstream's `rpc` mode and just
send it over `MessageChannel` instead of stdin/stdout?

**Revised position: yes, and we should move toward that.** An earlier draft argued
against it; that was wrong for PiDroid's architectural goals. The agent worker and
renderer should be **completely independent** (a future renderer could be Flutter,
not JS), and the agent worker should be extractable as a **standalone Pi-based
library** that other apps embed (the app supplies the renderer + the LLM; the
library supplies the agentic harness). That is *exactly* what upstream RPC mode is
for — so aligning with it, and extending it for A2UI, is the right direction.

### What actually exists upstream

`runRpcMode(runtimeHost: AgentSessionRuntime): Promise<never>`
(`dist/modes/rpc/rpc-mode.js`) drives **the same object PiDroid embeds** — an
`AgentSessionRuntime` — and contains the entire command/event/extension-UI loop:
`handleCommand` (prompt/steer/abort/model/session/bash/…), `session.subscribe(...)`
→ events, and `createExtensionUIContext()` for the dialog request/response
sub-protocol. The transport is `attachJsonlLineReader` + `writeRawStdout`, **wired
to stdio inside the function**. So:

- The **handler logic is upstream's, not something PiDroid must invent** — this is
  the correction to the "reimplement the command handlers" claim below.
- The only true coupling is the **transport** (stdio) and the JSONL framing.
- Upstream RPC mode **is** an out-of-process UI protocol (the `extension_ui_request`/
  `extension_ui_response` sub-protocol) — it is not "in-process TUI only." It is
  just limited today to **text/scalar** UI primitives.

### Direction

1. **Drive an `AgentSessionRuntime` over a transport-agnostic RPC layer.** Pursue an
   **upstream seam** so `runRpcMode` (or an extracted `RpcServer`) accepts a generic
   transport — a `{ onLine(cb), write(line) }` pair — instead of hardwiring
   stdio. The `jsonl.ts` helpers are already close (`serializeJsonLine`,
   `attachJsonlLineReader(stream, onLine)`); they just need a non-Node-stream entry.
   This is a clean, generally-useful upstream contribution; until it lands, a thin
   local adaptation of the same loop. PiDroid then carries it over `MessageChannel`
   (browser) / Tauri IPC (Android).
2. **Extend the protocol with A2UI, staying mostly compatible.** Add surface
   messages as **new** types in the existing envelope — `createSurface`/
   `updateComponents`/`updateDataModel`/`deleteSurface` as agent→client events,
   `surface_action`/`surface_error` as client→agent commands (plus the expand
   toggle (Part C) and tool-render surfaces (Part E)). Existing agent commands,
   events, and `extension_ui_request`/`response` are untouched — A2UI is purely
   additive. This is upstreamable: it generalizes RPC mode's UI sub-protocol from
   text primitives to A2UI.
3. **This fits the "independent renderer" goal better than the status quo, not
   worse.** PiDroid already runs the renderer *factory* (`registerMessageRenderer` →
   `Widget`) **inside the worker**, emitting declarative A2UI ops. So the widget
   logic lives in the library (worker) and the renderer only has to **draw A2UI** —
   a Flutter renderer needs an A2UI drawer, not a JS runtime. A2UI-over-RPC is the
   natural boundary for that split.

### Corrections to the earlier draft's arguments

- **"Layer mismatch / reimplement handlers" — withdrawn.** PiDroid embeds
  `AgentSessionRuntime`, which is precisely what `runRpcMode` consumes. The handler
  loop is reusable; the work is a transport seam, not reimplementation. "Reimplement
  the command handlers" only applies if we *keep* a fully custom protocol — the
  opposite of the recommendation here.
- **"No rendering layer" — reframed.** Correct that upstream has no A2UI, but RPC
  mode *does* have an out-of-process UI protocol; the right move is to **extend** it
  with A2UI (point 2), not to treat its absence as a reason to stay divorced.
- **"Forfeits transferables" — withdrawn for this boundary.** That concern is about
  the **agent-worker ↔ tool-pool** protocol (which transfers `MessagePort`s and is a
  **separate internal concern** — it need not use the RPC protocol at all). The
  **agent ↔ renderer** boundary (the one in scope here, and the one upstream already
  splits) carries only JSON-serializable data; JSONL/structured-clone is fine.

### Honest caveats

- `runRpcMode` is stdio-coupled today and the loop isn't exported transport-agnostically
  → needs the upstream seam (or a maintained local fork of that loop). This is the
  main work item and the main risk if upstream is unreceptive.
- High-frequency surface data-model patches become protocol events; fine over
  JSONL/MessageChannel, but keep updates coarse (batch where possible).
- `src/pi-rpc/types.ts` should **compose from upstream rpc/SDK types** rather than
  redeclare, so agent-control/event/dialog shapes track upstream (AGENTS.md), with
  A2UI types as the additive PiDroid layer.

---

## File map

| File | Action | For |
|---|---|---|
| `src/agent/extension-host.ts` | Modify | Introduce `pi.a2ui`; **hard-replace** upstream `pi.registerMessageRenderer` with a throw; **remove** `pi.ui` (Part B) |
| `src/agent/opfs-resource-loader.ts` | Modify | Extension module format decision (F2/F3): drop CJS-`new Function`; only-bundled (F2) or ESM blob-import + resolvable `@pidroid/widgets` (F3) |
| `src/agent/widgets/widget.ts` | Modify | `Widget.onOptionsChanged?`; renderer factory is `(message, options, surface)` — `options` 2nd (Part C1) |
| `src/agent/widgets/surface-runtime.ts` | Modify | Pass `options`/expand state into renderers; re-render on toggle (Part C) |
| `src/agent/pi-rpc-server.ts` | Modify | Expand toggle routing; `ctx.ui.loader`, richer `select`; bridge `string[]` widgets/header/footer (Parts A,C,D); tool-render hooks (Part E) |
| `src/pi-rpc/types.ts` | Modify | A2UI as **additive** message types over the upstream RPC envelope; surface-expand + tool-render events (Parts C,E); compose agent-control/event/dialog shapes from upstream rpc/SDK types (Part F) |
| `src/pi-rpc/*` (transport) + upstream | Modify / **upstream PR** | Transport-agnostic RPC layer: drive `AgentSessionRuntime` over `MessageChannel`/Tauri IPC via a `{ onLine, write }` seam instead of stdio; pursue upstream `runRpcMode`/`RpcServer` seam, thin local adaptation until then (Part F) |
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

1. **Extension module format (the one real decision — review Q1).** F2
   (bundled-only, drop builders from the API) or F3 (ESM blob-import with a
   runtime-resolvable `@pidroid/widgets`, drop builders, support user extensions)?
   See [Extension module format](#extension-module-format-the-real-driver-of-builders-on-pi).
   Recommendation: F3 if user-installed extensions matter near-term, else F2. Not
   F1. Decided already: hard switch, no aliases (per "app isn't live").
2. **RPC alignment scope/timing (Part F).** Pursue the upstream transport seam now
   (and a local adaptation in the interim), or land the A2UI feature work (Parts
   B–E) first on the current Pi RPC and converge the protocol after? The
   independent-renderer / standalone-library goals argue for doing the seam sooner;
   the feature work doesn't strictly block on it. Also: is an upstream PR for the
   transport seam + A2UI-over-RPC extension in scope, or a maintained local layer?
4. **Working indicator (D4):** simplified label/visibility mapping, or documented
   no-op?
5. **Tool-render naming:** `a2uiRenderResult`/`a2uiRenderCall` on `ToolDefinition`,
   vs a nested `a2ui: { renderResult, renderCall }` block, to keep the upstream
   `renderResult` name free for a future bridge.
6. **`sendMessage` parity:** should PiDroid's `sendMessage` match upstream's
   `options` (`triggerTurn`, `deliverAs: "nextTurn"`) and `Promise<void>` return?
