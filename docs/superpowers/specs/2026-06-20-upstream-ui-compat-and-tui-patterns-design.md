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
   extending it for A2UI ([Part F](#part-f--protocol-direction-review-q5--separate-spec) →
   [RPC migration spec](2026-06-20-agent-renderer-upstream-rpc-migration-design.md)).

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

- Making upstream interactive TUI `Component`s the *primary* UI path. Native A2UI
  patterns (Part D) are primary. Hosting `Component`s is a **possible opt-in
  compatibility layer** — reclassified from "out of scope" per review Q4; see
  [Part A](#part-a--feasibility-how-much-upstream-tui-can-we-support).
- Supporting custom editors / autocomplete (still out of scope).

---

## Part A — Feasibility: how much upstream TUI *can* we support?

**Question (review Q4):** can we support the full upstream `ctx.ui` + TUI API by
implementing it in terms of A2UI primitives and PiDroid widgets — and could touch be
fed through `handleInput` without conflicting with the raw key stream?

**Answer: yes to the high-level patterns (primary), and — per Q4 — hosting upstream
TUI `Component`s is also feasible as an opt-in compat layer.** A pi-tui `Component`
is `render(width): string[]` + `handleInput?(data: string)`:

- **`render(width): string[]`** → bridgeable: draw the lines as a monospace `Text`
  block. The `string[]` forms of `setWidget`/`setHeader`/`setFooter` already map
  cleanly.
- **`handleInput(data)`** — `data` is a **raw terminal-input string**: printable
  chars, escape sequences (`\x1b[A`), and — confirmed in
  `@earendil-works/pi-tui` (`stdin-buffer.d.ts`) — **mouse SGR sequences**
  (`\x1b[<button;x;y;M`). `parseKey`/`matchesKey` return `undefined` for unknown
  sequences, so components **ignore input they don't recognize**. There is also a
  private APC convention (`CURSOR_MARKER = \x1b_pi:c\x07`). This means input is an
  **extensible, non-conflicting channel**:
  - **Hardware keyboard** (desktop, phone + keyboard) → feed real key sequences;
    existing extensions work unchanged.
  - **Touch** → an **optional** additional input form, encoded as either the
    standard SGR mouse protocol (`\x1b[<button;x;y;M`) or a PiDroid-private APC
    sequence. Extensions that don't handle it simply ignore it (no synthesized key
    presses — we never fake arrows/enter from taps). Touch-aware extensions can opt
    in; otherwise interaction relies on a keyboard.

So hosting upstream `Component`s is **possible**, not impossible. The earlier
"fundamentally mismatched" claim was too strong.

**Strategy (recommended):**

1. **Native A2UI patterns are primary** (Part D): the best touch UX, and what
   `display_ui` builds on.
2. **Bridge the `string[]` subset** for `setWidget`/`setHeader`/`setFooter` so
   read-only upstream display widgets work immediately.
3. **A pi-tui `Component` host is a viable opt-in compat layer** (own work item, on
   demand): render `string[]` as styled text (ANSI parsed per [D4](#d4--working-indicator-pattern-4b--implement-fully-review-q8)),
   feed real keys when a keyboard is present, and optionally touch as above. It is a
   **compatibility layer only** — no expectation of looking native and no key
   synthesis. It earns its keep for keyboard form factors and for running existing
   TUI extensions unmodified; touch-first interactivity remains the job of native
   A2UI patterns.

This keeps PiDroid honest: native patterns for great mobile UX; a `Component` host
available for compatibility, with input as an additive (key + optional touch)
channel rather than a blocker.

---

## Part B — Namespacing & using the upstream API directly

**Question (review Q6 + follow-up):** namespace PiDroid's additions (e.g.
`pi.a2ui.registerMessageRenderer()`)? And why do we have "our own copy" of the API
at all — shouldn't we use the upstream API + types directly? What else diverges?

**We mostly do *not* have our own copy — and where we do, it should be minimized.**
Audit findings:

- **`pi` (ExtensionAPI) is upstream's, passed through.** `wrapPiForExtension`
  (`src/agent/extension-host.ts`) clones the real upstream `pi` and adds only two
  things: `registerMessageRenderer` (which **shadows** upstream's) and `ui`
  (builders + `history` + `registerCompactableType`). Everything else — `registerTool`,
  `registerCommand`, `sendMessage`, `sendUserMessage`, `appendEntry`, `exec`,
  `on`, … — is the upstream implementation, running against the embedded
  `AgentSessionRuntime`. So there is no parallel API to maintain; just two add-ons.
- **`sendMessage` is *not actually* diverged.** At runtime it's upstream's
  (`(message, options?) => Promise<void>`). The apparent divergence is a
  **documentation/typing artifact**: sample extensions cast `pi as unknown as
  {…}` to a hand-written narrow interface (to reach the PiDroid additions), and that
  cast under-declares upstream methods (e.g. `sendMessage(...) : void`). **Fix: ship
  a proper augmented type** — `type PidroidExtensionAPI = ExtensionAPI & { a2ui:
  A2uiExtensionApi }` — and have extensions use it. Upstream types + one typed
  addition; **no narrow casts**, no accidental divergence. (This is also why
  matching upstream `sendMessage` in the [Decided list](#decided-from-review) is
  nearly free — the impl already matches; only the *type surfaced to authors* was
  wrong.)
- **`ctx.ui` (ExtensionUIContext) is necessarily our own *implementation*, but of
  the upstream *interface*.** PiDroid is effectively a new GUI "mode" (like rpc mode
  provides its own `ExtensionUIContext`), so it implements the upstream interface
  against A2UI/native UI. It's typed `as ExtensionUIContext`. The real divergences
  there are behavioral, documented in
  [upstream-compat.md](../../agent/ui/upstream-compat.md): dropped `opts` (Q3 — being
  fixed), TUI-only methods stubbed (necessary), and — importantly — the factory
  methods (`setWidget(factory)`/`setHeader`/`setFooter`/`custom`) are cast to the
  upstream type but actually receive a `Surface`, not `(tui, theme)`. That cast
  hides a real incompatibility; the [string-array forms](#part-a--feasibility-how-much-upstream-tui-can-we-support)
  stay compatible.
- **Tool `renderCall`/`renderResult` are ignored** (upstream `ToolDefinition`
  accepts them; PiDroid drops them) → addressed via the nested `a2ui` block (Part E).
- **The pi-rpc protocol types diverge** → converged in the
  [RPC migration spec](2026-06-20-agent-renderer-upstream-rpc-migration-design.md).

So the **only intentional API-surface additions are A2UI-specific**, and the cleanup
is: move them under `pi.a2ui`, stop shadowing, and expose them via an augmented
upstream type instead of narrow casts.

### Namespacing (Q6)

Today PiDroid:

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
- **(F3, DECIDED) Move runtime loading to ESM** via blob/data `import()` with a
  runtime-resolvable `@pidroid/widgets` (an import map or a virtual module exposing
  the bundled widgets). User extensions use real `import`, and `pi.a2ui` carries
  **only** runtime-instance methods — no builders.

**Decision (review):** **F3.** User-installed extensions are a must-have for the
initial version, and ESM is the modern path. Drop the CJS-`new Function` loader;
load runtime extensions as ESM modules (blob/data `import()`).

**Import resolution — decided: specifier rewriting (not import maps).** Checked per
review: **import maps do not work in workers** — the HTML spec scopes import-map
resolution to the `Window` global, so `WorkerGlobalScope` (where PiDroid loads
extensions) ignores them. This is a spec-level limitation, not a version gate, so
WebView 148 doesn't change it. Therefore, before `import()`, **rewrite bare
specifiers** (`@pidroid/widgets`, and erase type-only `@earendil-works/*` imports)
to blob/asset URLs of PiDroid's prebuilt bundles, so no bare specifiers remain
(browsers reject bare specifiers in ESM without an import map). A small, correct
import rewriter (named/default/namespace/dynamic forms) in the loader.

**What remains on `pi.a2ui` after F3:** just the instance-bound methods —
`registerMessageRenderer` and `registerCompactableType`. Builders move to
`@pidroid/widgets` (now importable). `history()` should be **dropped** in favor of
upstream `ctx.sessionManager` (compose, don't redeclare) rather than kept on
`pi.a2ui`. Net: `pi.a2ui = { registerMessageRenderer, registerCompactableType }`.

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
   through the existing `surface_action`/event path (the A2UI message family in the
   [RPC migration spec](2026-06-20-agent-renderer-upstream-rpc-migration-design.md)).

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

### D4 — Working indicator (Pattern 4b) — implement fully (review Q8)

`WorkingIndicatorOptions = { frames?: string[]; intervalMs?: number }` ("frames
rendered verbatim; empty array hides"). This is **fully implementable** — there's
nothing terminal-specific about it: the streaming indicator slot cycles the provided
`frames` at `intervalMs` (and `frames: []` hides it; no args restores the default).
`ctx.ui.setWorkingIndicator(options?)` becomes functional rather than a no-op.

One caveat, handled by **parsing ANSI rather than stripping it** (review Q8):
frames may embed **ANSI SGR escape codes** for color/style (upstream notes
"extensions must add their own colors"). PiDroid renders to a GUI, not a terminal,
so it can't pass them through verbatim — but instead of discarding them, a small
**ANSI-SGR parser** converts them to PiDroid text styling (colored/bold/italic/
underline spans): truecolor (`38;2;r;g;b`) and 256-color map to their RGB; the
16-color palette maps to PiDroid theme colors; bold/italic/underline map to the
equivalent styles. So author-supplied colors are **preserved**, not dropped.

This ANSI→styled-text converter is a **shared building block**, reused by: the
working indicator, the `string[]` widget/header/footer/status bridge, and the
opt-in TUI `Component` host (whose `render()` lines are ANSI-styled). Build it once
(`src/agent/widgets/ansi-to-a2ui.ts` or similar).

### D5 — Dialog options `opts` (review Q3)

`confirm`/`select`/`input` accept `opts?: ExtensionUIDialogOptions = { signal?:
AbortSignal; timeout?: number }`. PiDroid **ignores** `opts` today — purely an
implementation simplification (the native dialogs were wired as a bare
request/response with no signal/timeout plumbing), **not** a design limit. Support
both:

- **`timeout`** — auto-dismiss after N ms, resolving the documented default
  (`select`/`input` → `undefined`, `confirm` → `false`), ideally with a live
  countdown in the dialog. This is *already* modeled in upstream RPC's
  `extension_ui_request` (`timeout` field, agent-side auto-resolve), so once the
  [RPC migration](2026-06-20-agent-renderer-upstream-rpc-migration-design.md) lands
  it comes almost for free; until then, a worker-side timer.
- **`signal`** — when the caller's `AbortSignal` fires, dismiss the open dialog and
  resolve the default. Wire abort → a `dismiss(requestId)` message to the renderer.

Track in `upstream-compat.md` (move `select`/`confirm`/`input` from "opts ignored"
to fully supported once done).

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

1. **Registration via a nested `a2ui` block on `ToolDefinition`** (decided, review
   Q7). Group the PiDroid renderers under `a2ui` so they don't shadow upstream's
   `renderCall`/`renderResult` (which return `Component`) and leave those names free
   for a possible future bridge:
   ```ts
   a2ui?: {
     renderResult?: (result, options: { expanded; isPartial }, surface: Surface, ctx) => void;
     renderCall?:   (args,   surface: Surface, ctx) => void;
   };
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

## Part F — Protocol direction (review Q5) → separate spec

The agent↔renderer protocol direction has its own spec:
[**Agent↔Renderer over Upstream RPC**](2026-06-20-agent-renderer-upstream-rpc-migration-design.md),
**to be implemented before** the feature work here. Summary: the agent worker and
renderer should be fully independent (a future renderer could be Flutter), and the
worker should be extractable as a standalone Pi-based library — which is what
upstream RPC mode is for. `runRpcMode(runtimeHost: AgentSessionRuntime)` already
contains the whole command/event/extension-UI loop over the exact object PiDroid
embeds; only its **transport** is hardwired to stdio. So we add a transport seam
(carry it over `MessageChannel`/Tauri IPC) and **extend the protocol with A2UI
additively** (surface messages alongside the existing agent/dialog messages).

Implications for the parts below: the **expand toggle** (Part C) and **tool-render
surfaces** (Part E) are A2UI messages in that extended protocol; the migration spec
reserves hooks for them. The two earlier objections that were withdrawn (transport
"reimplementation"; transferables) are addressed there. This spec assumes that
protocol exists.

---

## File map

| File | Action | For |
|---|---|---|
| `src/agent/extension-host.ts` | Modify | Introduce `pi.a2ui`; **hard-replace** upstream `pi.registerMessageRenderer` with a throw; **remove** `pi.ui`; export `PidroidExtensionAPI = ExtensionAPI & { a2ui: … }` for extensions to use instead of narrow casts (Part B) |
| `src/agent/opfs-resource-loader.ts` | Modify | F3: drop CJS-`new Function`; load extensions as ESM via blob `import()` with a **bare-specifier rewriter** (import maps don't work in workers) resolving `@pidroid/widgets`→blob URL |
| `src/agent/widgets/ansi-to-a2ui.ts` | **Create** | Shared ANSI-SGR → PiDroid styled-text converter (working indicator, `string[]` bridge, TUI Component host) — Q8 |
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
  expand/collapse toggles a custom surface; a tool with `a2ui.renderResult` renders
  inline and updates on partial/expand; `setWorkingIndicator` animates custom frames.
- **Android emulator (mandatory):** touches `src/agent/**`, `src/pi-rpc/**`,
  `src/agent/pi-rpc-server.ts` → per AGENTS.md run `npm run test:android`. Verify
  surface-expand and tool-render events over real Pi RPC / MessagePort. **No
  emulator in the authoring session; the implementing agent must run it.**
- **Journey:** tool-render surface created → updated across turns (partial→final) →
  expanded → rebuilt after worker restart.

## Decided (from review)

- **Extension format (Q1):** F3 — ESM runtime loading; user-installed extensions
  supported; `pi.a2ui = { registerMessageRenderer, registerCompactableType }`.
- **F3 import resolution:** **specifier rewriting**, not import maps (import maps
  are spec-excluded from workers).
- **Use upstream API + types directly:** `pi` stays upstream; expose additions via
  `type PidroidExtensionAPI = ExtensionAPI & { a2ui: … }` — **no narrow casts** in
  extensions (the casts were the only source of the apparent `sendMessage`
  divergence).
- **`sendMessage`:** match upstream verbatim (`options { triggerTurn, deliverAs }` +
  `Promise<void>`). The runtime impl already is upstream's; this is a typing fix.
- **No backwards compat:** hard switch (remove `pi.ui`; throw on upstream
  `registerMessageRenderer`).
- **`options` arg order (Q2):** `(message, options, surface)`.
- **Tool renderers (Q7):** nested `a2ui: { renderResult, renderCall }` on
  `ToolDefinition`.
- **Working indicator (Q8):** implement fully (frames + intervalMs); **parse ANSI
  SGR → PiDroid styling** (shared ANSI→styled-text util), preserving colors.
- **Dialog `opts` (Q3):** support `timeout` + `signal`.
- **Protocol (Q5):** separate [RPC migration spec](2026-06-20-agent-renderer-upstream-rpc-migration-design.md),
  implemented first.

## Open questions

_(none blocking — Q3 details pending the reviewer's later pass.)_
2. **F3 import resolution mechanism:** import map vs a virtual `@pidroid/widgets`
   module for runtime ESM extensions in the WebView — decide during implementation.
