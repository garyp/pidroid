# Extension UI via A2UI — Design Spec

**Status:** Approved design. Ready for implementation planning.

**Date:** 2026-05-30

**Supersedes/builds on:**
- [Extension Custom UI — Problem Statement and Design Sketch](../explorations/2026-05-21-extension-custom-ui-prd-sketch.md) (problem framing, design space, Gap 2)
- [Checklist Renderer Implementation — Takeaways](../explorations/2026-05-26-checklist-renderer-implementation-takeaways.md) (evidence from PR #5; follow-up items this spec resolves)
- [Checklist Renderer Design](2026-05-25-checklist-renderer-design.md) (the first built-in renderer; this spec generalizes it)

---

## Goals

- Any extension can define how its UI appears — in the chat history and in regions outside the chat stream — without shipping renderer code that crosses the worker/main-thread boundary.
- UI can be interactive (buttons, checkboxes, inputs, forms) with events routed back to the owning extension.
- The mechanism is safe for untrusted extensions: an extension can only describe UI from a fixed vocabulary; it cannot inject arbitrary rendering code onto the main thread.
- The frontend renderer is replaceable. Swapping React for Flutter or React Native must require reimplementing only the renderer, with zero changes to extension code or the worker-side API.
- Extensions opt into session-history/LLM participation explicitly; transient UI updates do not pollute the conversation record.

## Non-goals

- Pixel-perfect parity with upstream Pi TUI terminal rendering.
- Letting extensions restructure or navigate PiDroid's chat shell outside their own surfaces.
- Real-time/60fps custom canvas rendering.
- Backwards compatibility with the existing bespoke `checklist` renderer wire format. There is exactly one custom renderer today; it is migrated to this system rather than preserved.

---

## Background: the problem and why A2UI

Extensions run inside a Web Worker; the UI runs on the main thread; they communicate over the typed Pi RPC channel (`postMessage`). A renderer *function* defined in the worker cannot be called from the main thread — functions, closures, and module state do not cross `postMessage`. This is "Gap 2" from the exploration doc, and it is the core constraint.

The resolution adopted here is **server-driven UI (SDUI)**: the worker emits a declarative, JSON-serializable description of the UI it wants; the main thread renders it from a fixed component vocabulary. Only data crosses the boundary, never code.

A research spike (see Appendix A) evaluated A2UI, Microsoft Adaptive Cards, Airbnb Ghost, DivKit, Spotify HubFramework, and Meta Bloks. **A2UI** — Google's open (Apache 2.0) Agent-to-UI protocol — was selected as the foundation. The deciding factors, in priority order, were:

1. **Action model**: typed, transport-agnostic, data-bound events with no code serialization — exactly our boundary constraint.
2. **Catalog security model**: extensions reference component types by name from a fixed catalog; they cannot inject component implementations. This *is* our untrusted-extension safety property.
3. **Streaming/incremental updates**: a flat id-keyed component model with structure/data separation, enabling cheap partial updates.

Existing React/Flutter renderers were explicitly *not* a deciding factor — we are prepared to write our own renderers regardless, and will need to for the worker/Pi-RPC integration. A2UI is adopted as a *protocol and schema*, not as an implementation. Note there is no agent-side TypeScript SDK (only Python), so the worker side constructs schema-conforming JSON directly.

---

## Section 1 — Overview & architecture

### The rendering model

Extensions in the worker emit A2UI surface operations; the main thread hosts a **generic A2UI renderer with no knowledge of any specific extension type**. Operations travel over the existing Pi RPC channel rather than A2UI's usual HTTP/SSE transport.

#### Two vocabularies: Components vs. Widgets

The system has two distinct concepts that could both be called "components." We keep the A2UI name on the renderer side (so our wire and catalog match the spec verbatim) and rename the PiDroid worker-side concept:

- **Component** — a low-level A2UI UI primitive that lives in the catalog on the **renderer** side (`Text`, `Row`, `Button`, `CheckBox`). An extension references components by type name; the renderer owns their implementation. This matches A2UI exactly: the wire operation is `updateComponents`, the catalog is a catalog "of components," and component type names are plain strings. A tree of them is a `ComponentTree` of `ComponentNode`s.
- **Widget** — a high-level, stateful **worker**-side controller (`ChecklistWidget`, `ProgressWidget`). It owns interaction logic and *builds* component trees. This is the thing a factory returns. (The role is Pi-terminal's `Component`; we rename it to `Widget` here so the renderer-side name can stay aligned with A2UI.)

In one sentence: **worker-side Widgets build renderer-side Component trees.**

#### Three conceptual layers

The worker-side API has three conceptual layers. **These names are for this document only — they must not appear as `L1`/`L2`/`L3` labels in the code.** The implementation names each API for what it does.

**Surface protocol (lowest).** The post-creation A2UI wire operations carried over Pi RPC: `updateComponents`, `updateDataModel`, `deleteSurface`. The `Surface` handle (Section 3) exposes these as `updateComponents`, `updateDataModel`, and `delete`, plus a PiDroid-only `close` for overlays. The fourth A2UI operation, `createSurface`, is emitted by the **runtime** at placement time (Section 3 → Surface creation), not by extension code — so it is not a method on `Surface`.

**Surface render helper (middle).** A `render(surface, tree)` convenience function that constructs a full `ComponentTree` and calls `surface.updateComponents()` in one step. This is the everyday path for widgets that re-render wholesale. An optional diffing pass — send only changed components — can be layered in later without an API change. Widgets that need incremental control call the protocol operations directly instead.

**Widget library (highest).** Pre-built implementations of the `Widget` interface that compose catalog components via the render helper or protocol operations. Shipped as `@pidroid/widgets` (`ChecklistWidget`, `ProgressWidget`, `CardWidget`, …). Extension authors instantiate these instead of authoring component trees by hand, and can define their own widgets against the same interface. Built-ins have no privileged status.

### The Widget interface

PiDroid's `Widget` plays the role of Pi terminal's `Component`, with a contract adapted for a push (rather than pull) rendering model:

```typescript
// Pi terminal (reference)            // PiDroid
interface Component {                 interface Widget {
  render(width: number): string[]       action?(event: string, context: unknown): void
  handleInput?(data: string): void      dispose?(): void
  dispose?(): void                    }
}
```

- `action(event, context)` replaces `handleInput`. It receives typed A2UI user-action events routed back from the renderer via Pi RPC — a button tap, a checkbox toggle, a form submission. Dispatch is fire-and-forget; the widget responds by calling surface operations.
- `dispose()` runs when the surface is torn down.
- Both methods are optional. A widget that renders static content and never reacts implements neither — its factory renders once and returns an empty object.

There is intentionally **no `resize`/layout-change method** — see [Decision D1](#decision-d1--no-widget-level-resize).

### The factory pattern

Identical to Pi terminal's, with `tui: TUI` replaced by `surface: Surface`:

```typescript
// Pi terminal              // PiDroid
(tui: TUI, theme: Theme)    (surface: Surface, theme: Theme)
  => Component                => Widget

// Named for use in the ctx.ui signatures (Section 3):
type WidgetFactory = (surface: Surface, theme: Theme) => Widget
```

The factory runs in the worker. It wires up the widget, performs the initial render via `render(surface, tree)` or protocol operations, and returns the `Widget` for subsequent interactions. No code crosses the worker/main-thread boundary — only A2UI data operations, via Pi RPC.

### Why structure and data are separate

A2UI separates a surface's **component tree** (structure: which components exist, how they nest, what actions they carry — sent via `updateComponents`) from its **data model** (values: the text shown, which items are checked — patched via `updateDataModel`). Components bind their properties to data-model paths; a data-model patch re-renders only the bound components. This is what makes incremental updates cheap: a progress bar advancing 100 steps sends 100 tiny value patches rather than 100 full tree replacements. The full operation set is in Section 3; this note explains why the separation exists at the architecture level.

---

## Section 2 — The catalog

### What the catalog is

The catalog is the set of component types the renderer knows how to render. Extensions reference types by **name** in their component trees; they cannot inject new renderer code. This is the primary security property — an untrusted extension can only describe UI from a curated vocabulary.

The catalog is a **static, compile/deploy-time contract** shared out-of-band between the renderer and the worker. Per the A2UI spec, the agent (our worker) cannot define new component types on the fly; every type must already be implemented by the renderer. This is not a limitation to work around — it is the property that makes the system safe and the frontend portable.

### Catalog identity

A2UI scopes component type names per-**surface**, not per-component. Each `createSurface` operation declares a `catalogId`; the bare type names inside that surface are resolved against it. PiDroid defines a single catalog identified by a **URN** (location-independent; no DNS domain required, and it need not resolve to a real resource):

```
urn:pidroid:catalog:v1
```

The version lives in the identifier. Any breaking change to the catalog — removing or renaming a type, or changing a type's contract — requires bumping to `urn:pidroid:catalog:v2`. This is the stability boundary that insulates us from A2UI's pre-1.0 churn: the catalog id is the contract, and the renderer can map a given catalog version onto whatever the underlying A2UI schema version requires.

Component type names on the wire are **plain bare strings** (`"CheckBox"`, `"Column"`), never namespace-qualified. The catalog id on the surface supplies the namespace.

### The PiDroid catalog contents

The A2UI v0.9 **Basic Catalog** (`catalogId: https://a2ui.org/specification/v0_9/catalogs/basic/catalog.json`) defines 18 components: `Text`, `Image`, `Icon`, `Video`, `AudioPlayer`, `Row`, `Column`, `List`, `Card`, `Tabs`, `Modal`, `Divider`, `Button`, `TextField`, `CheckBox`, `ChoicePicker`, `Slider`, `DateTimeInput`. PiDroid's `urn:pidroid:catalog:v1` re-exports the subset it needs (reusing the reference implementations from `@a2ui/react`'s basic catalog under our own catalog id) and adds what's missing.

**Adopted from the Basic Catalog (exact spec names):**

| Type | Role / notes |
|---|---|
| `Row`, `Column`, `List` | Layout containers (`children` is a `ChildList` of component-id refs; `justify`/`align`/`direction`) |
| `Card` | Container with a single `child` id ref |
| `Text` | Styled text. **Headings are `Text` with `variant: "h1".."h5"`** — there is no separate `Heading` component (`variant` ∈ h1–h5 / body / caption) |
| `Image`, `Icon` | Media |
| `Divider` | Visual separator |
| `Button` | Tap/click trigger. Takes a single `child` id ref (e.g. a `Text`) + `variant`, **not** a bare label prop |
| `TextField` | General text entry (`label`, `value`, `variant` ∈ longText / number / shortText / obscured). This is A2UI's text-input component — there is no `TextInput` |
| `CheckBox` | A single labelled toggle (`label`, `value`). **Note the capital `B`** — the spec name is `CheckBox`, not `Checkbox` |
| `ChoicePicker` | Single- *and* multi-select via `variant` ∈ mutuallyExclusive / multipleSelection. There is no separate `MultipleChoice` component |
| `DateTimeInput` | Date/time picker (`value` ISO-8601, `enableDate`, `enableTime`) |

**PiDroid additions (not in the Basic Catalog):**

| Type | Justification |
|---|---|
| `ProgressBar` | Display-only progress indicator. The Basic Catalog's nearest primitive is `Slider`, which is an *interactive* input; a read-only progress indicator needs its own component. (Open implementation choice: ship a custom `ProgressBar` vs. render a read-only `Slider` — see Resolved verifications.) |

The Basic Catalog already covers `CheckBox` and `TextField`, so — unlike an earlier draft of this spec — they are **adopted, not additions**. `ProgressBar` is the only genuine addition the walking-skeleton-era catalog needs.

### Policy: when to add a catalog entry

Catalog entries live in the renderer. Adding one requires a renderer change — a PiDroid release plus equivalent work in every future frontend (Flutter, React Native). The bar is therefore high.

**Add a catalog entry only when** the component has rendering semantics that genuinely cannot be composed from existing components: a syntax-highlighted code block (needs a tokenizer at render time), a chart (needs a canvas/SVG renderer), a map, a video player.

**Do not add a catalog entry when** the component is merely awkward to compose but technically possible. A checklist is a `Column` of `Row(CheckBox, Text)` pairs. A settings form is `Column(TextField, …, Button)`. A status card is `Card(Text, Text, Button)`. Verbose composition belongs in the worker-side Widget library, not the renderer.

Most new UI capability ships as worker-side widgets in `@pidroid/widgets`, which can evolve without touching the renderer. Keeping the renderer thin and the catalog stable is what keeps the frontend portable.

---

## Section 3 — Worker-side API

### Surface creation (who emits `createSurface`)

A2UI has four surface operations: `createSurface`, `updateComponents`, `updateDataModel`, `deleteSurface`. `createSurface` is the only one **not** exposed to extension code. The PiDroid runtime emits it at *placement* time — when a slot is assigned (`setWidget`/`setHeader`/`setFooter`), an overlay opens (`custom`), or a registered message renderer fires for a new chat entry. The runtime generates the `surfaceId` (for in-chat surfaces, derived from the anchor entry id; for slots, from the slot+key) and attaches `PIDROID_CATALOG_ID`. By the time a factory runs, its surface already exists; the factory receives a live `Surface` handle and only ever issues *post-creation* operations.

### The Surface handle

`Surface` is the typed handle over a surface's post-creation operations plus the Pi RPC transport. Three of its methods map directly to A2UI wire operations; `close` is a PiDroid-only convenience for overlays:

```typescript
interface Surface {
  // A2UI updateComponents — add or update components by id (upsert). Structure.
  updateComponents(components: ComponentNode[]): void

  // A2UI updateDataModel — patch a single value in the surface's data model. Values.
  updateDataModel(path: string, value: unknown): void

  // A2UI deleteSurface — tear down the surface.
  delete(): void

  // PiDroid-only (overlays): dismiss and resolve the enclosing custom() promise.
  // Internally also deletes the surface.
  close<T>(result?: T): void
}
```

> `updateComponents` matches the A2UI wire operation name verbatim (Section 1 keeps the renderer-side "component" vocabulary). There is no extension-facing method for `createSurface` (runtime-only, above).

The render convenience helper is **separate** from `Surface` — a utility layered above the protocol, not a method on the protocol boundary:

```typescript
// Constructs the full component tree and calls surface.updateComponents(). The everyday path.
function render(surface: Surface, tree: ComponentTree): void
```

Most widgets call `render(surface, tree)`. Widgets that benefit from incremental updates — a progress bar, a live result list — call `surface.updateDataModel(path, value)` (or `surface.updateComponents(...)` for partial structural changes) directly. `close()` is meaningful only on surfaces created by `ctx.ui.custom()`.

> Wire shapes are **confirmed** against the A2UI v0.9 schemas (`server_to_client.json`, `client_to_server.json`): every server-to-client message is `{ version: "v0.9", <op>: {...} }`. `createSurface` carries `{ surfaceId, catalogId, theme?, sendDataModel? }`. `updateComponents` carries `{ surfaceId, components: ComponentNode[] }` — a **flat array** in which exactly one node has `id: "root"`; each `ComponentNode` has an `id` plus a `component` discriminator const (e.g. `"Text"`) and that type's properties, with children referenced by id via a `ChildList` (never inlined). `updateDataModel` carries `{ surfaceId, path?, value? }` (single path+value; omit `value` to delete at `path`; omit `path` or use `/` for the whole model). `deleteSurface` carries `{ surfaceId }`. Data bindings are `{ "path": "<JSON Pointer>" }`.

### `ctx.ui` — aligned with Pi terminal

Method names, signatures, and semantics match Pi terminal's `ctx.ui` as closely as possible. The only structural change is `tui: TUI` → `surface: Surface` in factory signatures.

**String-only methods (no factory; identical to Pi terminal):**

```typescript
ctx.ui.setStatus(key: string, text: string | undefined): void
ctx.ui.setTitle(title: string): void
ctx.ui.setWorkingMessage(message?: string): void
ctx.ui.setWorkingVisible(visible: boolean): void
```

**Factory-based out-of-chat surfaces:**

```typescript
ctx.ui.setWidget(
  key: string,
  factory: WidgetFactory | undefined,
  options?: { position: "aboveEditor" | "belowEditor" }
): void

ctx.ui.setHeader(factory: WidgetFactory | undefined): void
ctx.ui.setFooter(factory: WidgetFactory | undefined): void
```

Passing `undefined` removes the surface and restores the default, matching Pi terminal.

**Overlay (returns a value):**

```typescript
ctx.ui.custom<T>(
  factory: (surface: Surface, theme: Theme, done: (result: T) => void) => Widget,
  options: { overlay: true; overlayOptions?: OverlayOptions }
): Promise<T>
```

The overlay factory receives a third argument, `done(result)`; calling it dismisses the overlay and resolves the returned promise. `OverlayOptions` mirrors Pi terminal's (anchor, width, maxHeight, responsive `visible()` callback, focus management). Responsive visibility here is a *renderer-side* concern — it never round-trips to the worker.

**Platform-native dialogs (no A2UI surface; map to native mobile UI):**

```typescript
ctx.ui.select(title: string, options: string[]): Promise<string>
ctx.ui.confirm(title: string, message: string): Promise<boolean>
ctx.ui.input(title: string, placeholder?: string): Promise<string>
ctx.ui.notify(message: string, type?: "info" | "warning" | "error"): void
```

These are pass-through — PiDroid renders native bottom sheets, alerts, and toasts. No surface machinery involved.

### In-chat rendering: `pi.registerMessageRenderer`

```typescript
type MessageWidgetFactory<T = unknown> = (
  message: CustomMessage<T>,
  surface: Surface,
  theme: Theme
) => Widget

pi.registerMessageRenderer<T>(
  customType: string,
  factory: MessageWidgetFactory<T>
): void
```

The factory receives the message (with `details` typed as `T`), the surface for this chat entry, and the theme; it renders and returns the widget. Running in the worker, it resolves Gap 2: the factory and widget logic stay worker-side, communicating with the main-thread renderer only through surface operations over Pi RPC.

```typescript
pi.registerMessageRenderer<ChecklistData>("checklist", (message, surface, theme) => {
  return new ChecklistWidget(message.details, surface, theme)
})
```

### Widget lifecycle

```
factory(surface, theme[, done])   →  Widget
        │   (factory performs the initial render)
        ▼
widget.action(event, context)     ← user interactions (zero or more)
        ▼
widget.dispose()                  ← surface removed
```

All methods on the returned widget are optional.

### Widget library (`@pidroid/widgets`)

Pre-built `Widget` implementations. Each takes typed constructor arguments, manages its surface via the render helper or incremental operations, and implements `action` as needed. Initial set: `ChecklistWidget`, `ProgressWidget`, `CardWidget`. New widgets are worker-side code that composes catalog components — added with no renderer change.

---

## Section 4 — Surface placement & session persistence

### Two placement types

**In-chat surfaces** appear inline in the conversation at the position where they were created, via `pi.registerMessageRenderer` + a matching `pi.sendMessage({ customType })`. They are **always anchored** to a session message — that anchor is what gives the surface its place in the timeline on reload. (The API enforces this structurally: in-chat surfaces only exist through the message-renderer path, which always produces an anchor.)

**Out-of-chat surfaces** occupy named slots outside the chat stream, created via `ctx.ui.setWidget` / `setHeader` / `setFooter` / `custom`. They have no position in the message sequence and no session anchor.

### Slot enum

```typescript
type SurfaceSlot =
  | "header"        // Above the chat area        (Pi setHeader)
  | "footer"        // Below the chat area         (Pi setFooter)
  | "above-chat"    // Panel above the message list (Pi setWidget "aboveEditor")
  | "above-input"   // Panel above the input area   (Pi setWidget "belowEditor")
  | "overlay"       // Floating modal surface       (Pi custom + overlay: true)
  | "sidebar"       // Side panel — PiDroid-only, no Pi terminal equivalent
```

Starting as a closed enum; loosen to an open string later only if an extension genuinely needs a slot these don't cover. The renderer maps each slot to a physical position responsively (e.g. `sidebar` → fixed right panel on tablet, swipe-up sheet on phone). Extensions declare intent; the renderer owns placement.

### Surfaces and session history are orthogonal

Surfaces are rendering state. Session history is the conversation record. They are managed independently.

Surface operations (`updateComponents`, `updateDataModel`, and the `render` helper) are applied in memory and **never** write to the session JSONL. The session JSONL changes only when an extension explicitly calls `pi.sendMessage()`.

This is the resolution of the orthogonality insight: extensions opt into session-history/LLM participation deliberately, at the moments that matter; everything else is transient.

**In-chat surfaces** have a mandatory anchor — the `sendMessage` that created the entry, whose `content` field is what the LLM sees. Subsequent updates the LLM should be aware of require another `sendMessage`. Purely visual updates (a checkbox toggling, a progress bar advancing) use surface operations only:

```typescript
// Visual update only — in memory, not in session history
render(surface, buildChecklistTree(updatedItems))

// Milestone worth recording — explicit opt-in.
// display: false updates LLM context without adding a visible chat message.
await pi.sendMessage({
  customType: "checklist",
  display: false,
  content: "Groceries: 3/3 items checked",
  details: updatedItems,
})
```

`display` and the `CustomMessage<T>` shape (`customType`, `content`, `display`, `details`) are upstream Pi API, not PiDroid additions.

**Out-of-chat surfaces** are transient: no anchor, no JSONL records, invisible to the LLM unless the extension separately calls `sendMessage`. An extension that wants such a surface restored after a worker restart reconstructs it itself on `session_start`.

### State reconstruction on reload

Because surface operations are not persisted, a fresh worker rebuilds surface state from session history. The registered renderer factory is given the original anchor message; the extension reconstructs current state from history before rendering. The `reconstructFromHistory` helper (Section 6) removes the boilerplate:

```typescript
pi.registerMessageRenderer<ChecklistData>("checklist", (message, surface, theme) => {
  const current = reconstructFromHistory<ChecklistData>(
    pi.session.messages, "checklist", d => d.listId
  )
  const state = current.get(message.details.listId) ?? message.details
  return new ChecklistWidget(state, surface, theme)
})
```

The registration-before-replay ordering (extensions register renderers before `session_switched` fires) is a confirmed-safe contract from PR #5 — no fallback flash on reload.

### Surface deletion

`surface.delete()` removes the interactive surface. For in-chat surfaces the anchor remains in the JSONL as an immutable record that the surface existed at that point; the renderer shows the surface's last state read-only rather than recreating it interactively. To give the LLM clean narrative closure, the extension emits a final entry:

```typescript
surface.delete()
await pi.sendMessage({
  customType: "checklist",
  display: false,
  content: "Checklist 'Groceries' completed: 3/3 checked",
  details: finalItems,
})
```

---

## Section 5 — Main-thread renderer

### A generic A2UI renderer

The renderer has no knowledge of specific extension types. It receives surface operations over Pi RPC and renders them against the `urn:pidroid:catalog:v1` catalog. The current `CustomMessage.tsx` + type-specific registry (`message-renderer-registry.ts`) are replaced by this single generic renderer.

PiDroid uses the official A2UI reference renderer — npm `@a2ui/react` paired with `@a2ui/web_core`, imported via the versioned `/v0_9` subpath. (May 2026 research confirmed `@a2ui/react@0.10.0` exists, is Apache-2.0, supports both v0.9 and v0.10 protocols through versioned entrypoints, and exposes a *pluggable* catalog API — so building a custom renderer from scratch is unnecessary.) `@a2ui/web_core`'s `MessageProcessor` consumes the raw server-to-client operations; `@a2ui/react`'s surface component renders the processed state; a custom `Catalog` maps PiDroid's component type names to React implementations. The only remaining check is React-19 peer compatibility in our Vite/Tauri build — gated as the first plan task, with a thin custom renderer over the same operations as the documented fallback if it fails.

### Catalog registration

Registration is **namespaced by catalog id**. A2UI resolves a component type name only within the surface's declared `catalogId`, and `@a2ui/web_core`'s `MessageProcessor` is explicitly constructed with a *list* of catalogs, resolving each surface's declared `catalogId` against them. So registration is per-catalog — a `Catalog(catalogUrl, components)` instance keyed by its id — not a flat global map of bare type names. We assemble PiDroid's catalog once at app boot, before any surface renders. Conceptually:

```typescript
// Conceptual shape — concrete API is @a2ui/web_core's Catalog +
// createComponentImplementation; exact signatures pinned in the plan.
const pidroidCatalog = buildCatalog(PIDROID_CATALOG_ID, {
  Text: TextComponent,
  Row: RowComponent,
  Column: ColumnComponent,
  Button: ButtonComponent,
  CheckBox: CheckBoxComponent,   // note the capital B — A2UI's spec name
  ProgressBar: ProgressBarComponent,
  // ... full PiDroid catalog (urn:pidroid:catalog:v1)
})
```

Most of these implementations are reused from `@a2ui/react`'s basic-catalog components (they already implement `Text`/`Row`/`Column`/`Button`/`CheckBox`/etc.); only genuine additions like `ProgressBar` are hand-written. This is the only place component type names bind to rendering code. Extensions never touch it.

Namespacing matters for two reasons, both already in the design: (1) it makes the catalog-id-as-stability-boundary real — when we bump to `urn:pidroid:catalog:v2`, the renderer can register both `v1` and `v2` component sets side by side and serve in-flight `v1` surfaces during a migration; (2) it keeps the door open to a future third-party catalog without bare-name collisions (e.g. two catalogs both defining `Card`). The renderer resolves an incoming surface's `catalogId` + component `type` against this registry; an unknown `(catalogId, type)` pair renders the `[custom: type]` fallback placeholder rather than throwing (see error handling below).

> A2UI does **not** specify a merge/precedence rule for component-name collisions *within* a single merged catalog. We sidestep this entirely: PiDroid ships exactly one catalog id at a time, and the two-level registry keys every component by its catalog, so collisions across catalogs cannot occur.

### Surface containers

**In-chat surfaces** render inside `MessageList`: each anchor message owns a surface id, and `MessageList` places a `<SurfaceContainer surfaceId={…} />` at the right position. Incoming `updateComponents`/`updateDataModel` events re-render the container.

**Out-of-chat surfaces** render in named slot containers (`<SlotContainer slot={…} />`) in the app layout. Creating a surface for a slot assigns its id to that container.

Both container types share the same surface-rendering logic; only their position in the React tree differs.

### Action routing

When the user interacts with a rendered component, A2UI emits a client-to-server `action` message with `{ name, surfaceId, sourceComponentId, timestamp, context }` — all five fields required (`name` is the component's `action.event.name`; `sourceComponentId` is the component that fired; `timestamp` is ISO-8601). PiDroid routes it to the worker via a Pi RPC command; the worker-side client dispatches it to the **Widget** registered for that surface, calling `widget.action(name, context)`. Dispatch is fire-and-forget; the Widget responds with surface operations if needed.

### Error handling

A2UI defines exactly two client-to-server message types: `action` and `error`. We adopt `action` as above. We handle `error` at the **framework level only — it is not part of the extension-facing `Widget` API** (there is no `onError`). See [Decision D2](#decision-d2--framework-level-error-handling-no-extension-facing-error-api).

On a failed surface operation (unknown component type, malformed tree, unresolvable data binding), the renderer:
1. Renders the `[custom: type]` fallback for that one surface, so the user sees something is wrong rather than a blank, **and**
2. Emits the A2UI `error` message back to the worker over Pi RPC.

The worker-side runtime receives the `error` and fails clear: it logs loudly and surfaces the failure to the developer (dev builds may throw). It does **not** route the error to the widget, and it does **not** tear down the agent session — an isolated render failure in one surface must not destroy the whole conversation. That bounded blast radius is the specific reason this path degrades rather than hard-failing the worker.

### Frontend portability

The renderer is isolated from the Pi RPC wiring: it consumes surface operations through a defined interface and maps them to React via the catalog registry. Swapping React for Flutter means (1) implement a Flutter renderer mapping the same catalog type names to Flutter widgets, and (2) keep the Pi RPC wiring, surface-operation dispatch, and worker-side API unchanged. The catalog is the portability boundary; as long as both frontends implement `urn:pidroid:catalog:v1`, worker-side extension code runs identically on both.

This also keeps open the longer-term direction (out of scope here, but not foreclosed): if the renderer stays free of domain knowledge, PiDroid's own chat shell could eventually be expressed as worker-emitted widgets over the same pipeline, making the React frontend a pure renderer shell. The design constraint that preserves this option is keeping the `Pi RPC ↔ surface engine` wiring cleanly separable from the renderer itself.

---

## Section 6 — Infrastructure

Three supporting pieces that don't belong to a single layer, resolving the follow-up items flagged in the takeaways doc.

### State reconstruction helper

Surface operations aren't persisted, so on reload an extension rebuilds state from history. Today every extension hand-writes this walk (`sample-checklist` does it in ~15 lines). The helper collapses it:

```typescript
function reconstructFromHistory<T>(
  history: SessionMessage[],
  customType: string,
  keyFn: (details: T) => string
): Map<string, T>
```

It scans history for `customType`-matching entries, keys each by `keyFn(details)`, and returns the latest `details` per key — the current state.

It is a **thin utility, not a framework.** Extensions call it explicitly inside their factory; it does not hook session lifecycle events or own any state. This matches the orthogonality principle from Section 4 — the framework never silently reconstructs on the extension's behalf.

### Shared type constants

The wire protocol matches string identifiers on both sides — `customType` names, slot names, component type names, JSONL entry-type strings, event names. A typo is a silent no-render, not a compile error. (PR #5 hit exactly this: a reconstruction filter checked the wrong entry-type string and silently did nothing for the entire prior implementation.) A shared constants module gives both sides one source of truth:

```typescript
export const PIDROID_CATALOG_ID = "urn:pidroid:catalog:v1"

export const Slots = {
  Header: "header", Footer: "footer",
  AboveChat: "above-chat", AboveInput: "above-input",
  Overlay: "overlay", Sidebar: "sidebar",
} as const

// Component type names for the PiDroid catalog (urn:pidroid:catalog:v1).
// Names match A2UI's Basic Catalog verbatim (CheckBox, TextField, ChoicePicker);
// ProgressBar is the one PiDroid addition. There is no Heading (Text variant)
// and no MultipleChoice (ChoicePicker variant).
export const ComponentTypes = {
  Row: "Row", Column: "Column", List: "List", Card: "Card",
  Text: "Text", Image: "Image", Icon: "Icon", Divider: "Divider",
  Button: "Button", CheckBox: "CheckBox", TextField: "TextField",
  ProgressBar: "ProgressBar", DateTimeInput: "DateTimeInput",
  ChoicePicker: "ChoicePicker",
} as const

// JSONL entry-type strings that bit us before
export const EntryTypes = {
  CustomMessage: "custom_message", Custom: "custom", CustomEntry: "custom_entry",
} as const
```

Every `createSurface` carries `PIDROID_CATALOG_ID`. `SurfaceSlot` derives from `typeof Slots[keyof typeof Slots]` rather than being a hand-maintained second copy — the "type composition with upstream" convention applied internally.

### Session compaction

Transient surface operations already solve the worst of the N-snapshots problem from PR #5: a checklist with 100 toggles writes nothing to JSONL unless the extension explicitly records milestones. But an extension that records *some* milestones (e.g. a `display: false` "current state" entry on each meaningful change) can still accumulate redundant entries for one logical surface over a long session.

Compaction is a worker-boot sweep that, for entries sharing a `customType` + reconstruction key, keeps only the latest `display: false` snapshot and drops superseded ones — the same keying `reconstructFromHistory` uses. Visible entries (`display: true`) are never compacted; they are part of the readable conversation.

Compaction is **opt-in per `customType`**: only the extension knows whether intermediate snapshots carry standalone meaning, so it registers which types are safe to collapse. Default is no compaction.

This subsumes the deferred `update_custom_message` in-place-update API from the takeaways doc: in-place visual update is now just surface operations, and history growth is bounded by compaction rather than by mutating past entries.

---

## Recorded decisions

### Decision D1 — No widget-level `resize`

**Decision:** The `Widget` interface has no `resize`/layout-change method. Responsive layout is owned entirely by the renderer, using A2UI's layout primitives (`Row`/`Column` weights, `Card`).

**Why considered:** Pi terminal's `Component.render(width)` is a layout-change callback (called on initial layout and on terminal resize). PiDroid has direct analogues — phone rotation, tablet split-screen, window resize — which suggested a `resize(width, height)` method so a widget could restructure at breakpoints (e.g. table ↔ stacked list).

**Why rejected for now:** A2UI deliberately has **no** resize/viewport mechanism. Its only client-to-server messages are `action` and `error`; its design philosophy is "renderer owns responsive layout, agent owns content." A2UI's layout system is far richer than terminal character arrays, so the `render(width)` parallel is weaker than it first appears — renderer-side reflow covers the common cases. Adding `resize` would be a PiDroid-only mechanism outside A2UI's model, bolted onto a parallel side channel, for a need we don't yet have.

**Re-add path if needed:** Do not add a side channel. Instead surface layout changes *through A2UI's existing action protocol*: on mount/resize the renderer emits a `pidroid:resized` action carrying `{ width, height }` in its `context`. The widget updates the data model with layout-affecting values (e.g. `/compact = true`) and data-bound components adapt. This keeps responsive layout inside the action model rather than introducing a new message type. Adopt only when a concrete "restructure at breakpoint" use case appears.

### Decision D2 — Framework-level `error` handling, no extension-facing error API

**Decision:** A2UI's `error` client-to-server message is handled at the framework level (diagnostic + fail-clear). It is not exposed on the `Widget` interface; there is no `onError`.

**Why:** A2UI's `error` exists largely because its "agent" is often an LLM generating UI on the fly — the error feeds back so the model can regenerate a corrected tree. That loop does not apply to PiDroid: extensions are deterministic TypeScript, so a malformed tree is a code bug, not something to self-correct at runtime. Routing render errors to extension code would invite swallowing real bugs.

**Behavior:** Renderer shows the fallback placeholder for the one failed surface *and* reports the `error` to the worker over Pi RPC; the worker-side runtime logs loudly / surfaces to the developer (dev builds may throw), without tearing down the agent session. See Section 5 → Error handling.

---

## Resolved verifications (May 2026 research)

These were open at design time and are now settled against the actual A2UI v0.9 schemas and published packages. Two small implementation-time checks remain, called out below.

1. **A2UI schema version + wire shapes — RESOLVED.** Pinned to **v0.9** (`google/A2UI`, `specification/v0_9/`). Exact shapes are recorded in Section 3's wire-shape note and Section 5's action note: every S→C message is `{ version: "v0.9", <op>: {...} }`; the C→S message key is **`action`** (not `userAction`) with `{ name, surfaceId, sourceComponentId, timestamp, context }`; component nodes use a `component` discriminator const. *Remaining check:* `@a2ui/react`'s latest published version is `0.10.0` — pin the `/v0_9` import subpath so we render the v0.9 protocol.
2. **Catalog primitive set — RESOLVED.** Verified against `specification/v0_9/catalogs/basic/catalog.json` (18 components). Corrected names folded into Section 2: `CheckBox` and `TextField` are **in** the Basic Catalog (adopted, not additions); `MultipleChoice` and `Heading` do not exist (use `ChoicePicker` variant and `Text` variant); **`ProgressBar` is the sole genuine addition.** *Remaining choice:* ship a custom `ProgressBar` vs. render a read-only `Slider` — defer to the catalog plan.
3. **React renderer — RESOLVED: adopt the official package.** `@a2ui/react` (+ `@a2ui/web_core`) is published, Apache-2.0, and has a pluggable catalog API (`Catalog` + `createComponentImplementation`). We adopt it rather than build a custom renderer. The one gating risk — React-19 peer compatibility in our Vite/Tauri build — is the **first task of the walking-skeleton plan**, with a thin custom renderer over the raw operations as the documented fallback.
4. **Agent-side TS SDK — RESOLVED: none exists.** A2UI ships only Python and Kotlin agent SDKs. The worker constructs schema-conforming JSON directly via hand-authored typed builders (validated against `server_to_client.json`).

---

## Test coverage (per AGENTS.md three-layer policy)

- **Unit (vitest):** `Surface` operation construction; the `render` helper; `reconstructFromHistory`; compaction sweep; each `@pidroid/widgets` widget's tree-building and `action` handling in isolation (mock surface).

- **Playwright E2E:** this is a UI-heavy system, so the E2E layer is the acceptance gate for *visual appearance* and *user-visible behavior* — not just wire round-trips. The renderer-side unit tests confirm a given `ComponentNode[]` produces the right React tree; the E2E tests confirm the rendered tree actually looks and behaves correctly in a real browser. Coverage:

  - **Per-component rendering & interaction** — one spec per catalog component type, each driving the component through a real surface from the worker and asserting on the DOM the user sees:
    - *Layout containers* (`Row`, `Column`, `Card`): children (referenced by id via `ChildList`) render in the declared order/orientation; nesting works; `Card` chrome appears.
    - *Text variants* (`Text` with `variant` h1–h5 / body / caption): correct text content and heading level/role in the DOM.
    - *Button*: its `child` (e.g. a `Text`) renders; click dispatches the expected `action` (with `name`) back to the worker; disabled state blocks dispatch.
    - *CheckBox*: full toggle round-trip (click → `action` → worker emits updated snapshot → checkbox reflects new `value`); read-only checkbox (no `handlerSubKey`) is non-interactive.
    - *TextField*: typing updates the bound data-model path; submit/blur dispatches the value; bound default value pre-populates; `variant` (shortText / longText / number / obscured) behaves.
    - *ProgressBar*: reflects a `value` from the data model and updates in place when the worker patches the data model (no new chat entry).
    - *ChoicePicker*: both `variant`s — `mutuallyExclusive` (single-select) and `multipleSelection` (multi-select); selection dispatches the chosen option id(s).
    - *DateTimeInput*: a selected date/time dispatches a well-formed value.
  - **Surface lifecycle & placement** — in-chat surface anchors at its chat position and persists across later turns; out-of-chat slot placement (`header`, `footer`, `above-chat`, `above-input`, `sidebar`) renders in the correct region; overlay `custom()` opens, resolves via `close(result)`, and returns the result to the awaiting worker call; `delete()` / `deleteSurface` removes the surface.
  - **Incremental update paths** — `updateComponents` re-renders structure without remounting unaffected siblings; `updateDataModel` updates bound values in place (distinguishes the in-place-update path from the snapshot-per-change path).
  - **Responsive slot remapping** — narrow viewport collapses `sidebar` into its fallback slot; verifies the placement logic at real breakpoints.
  - **Error fallback** — a malformed/unknown component type renders the fallback per [Decision D2](#decision-d2--framework-level-error-handling-no-extension-facing-error-api) without tearing down the surrounding surface or chat.
  - **Coexistence** — an interactive (`sample-checklist`) surface and a read-only (`todo`) surface render in the same session without interfering.

- **Screenshot / visual-regression (optional, deferrable):** add Playwright `toHaveScreenshot()` snapshot assertions for a representative gallery of each catalog component in its default, interactive, and error states, plus the out-of-chat slot layouts at desktop and narrow breakpoints. This catches CSS/layout regressions the DOM-assertion tests miss. **Flagged as optionally deferrable to a separate project** — snapshot baselines need per-platform regeneration (font/rendering differences between CI and Android WebView), so the maintenance cost may outweigh the value until the catalog stabilizes. Recommendation: land the DOM-assertion E2E specs above first; add screenshot baselines once the component set is frozen.

- **Android emulator:** surface operations over real Pi RPC / MessagePort, action round-trips through the worker-tauri-host bridge, catalog rendering under Android WebView CSP. (Touches `src/agent/**`, `src/lib/worker-tauri-host.ts`, and Pi RPC — Android verification is mandatory.)

- **Journey tests:** state survives worker restart (reconstruction); a surface created in one turn and updated across later turns; an out-of-chat surface coexisting with in-chat surfaces.

---

## Appendix A — SDUI framework research summary

A research spike compared agent-to-UI / SDUI options. Condensed findings:

| Framework | Schema | Streaming/incremental | No code serialization | Open spec | Fit |
|---|---|---|---|---|---|
| **A2UI v0.9** | JSON/JSONL | Yes (flat id-keyed upsert + data-model patches) | Yes (by design) | Apache 2.0 | **Selected** |
| Adaptive Cards v1.6 | JSON | No (full card replace; `Action.Execute` needs a bot backend) | Yes | MIT | Moderate |
| Airbnb Ghost | GraphQL | No | Yes | Closed | N/A |
| DivKit (Yandex) | JSON | Minimal (`set_state`) | Yes | Apache 2.0 | Poor (no React/Flutter renderer) |
| Spotify HubFramework | JSON | — | — | Deprecated, iOS-only | N/A |
| Meta Bloks | JSON (proprietary) | Unknown | N/A | Closed | N/A |

**Why A2UI won** (renderer availability explicitly excluded as a deciding factor): the action model (typed, transport-agnostic, data-bound, no code crossing), the catalog security model (named-type vocabulary, no component injection), and streaming via structure/data separation. Adaptive Cards has no streaming and assumes an HTTP bot backend; everything else is deprecated, closed, or lacks the renderers and streaming we'd want.

**Related protocol — AG-UI (CopilotKit):** a transport/event protocol (the "envelope") that can carry A2UI payloads. PiDroid does not need it — Pi RPC already serves as our typed bidirectional event/command channel (our "AG-UI equivalent"). AG-UI becomes relevant only if PiDroid later exposes extensions over a network transport.

Primary sources: a2ui.org (concepts/catalogs, specification v0.8 and v0.9), github.com/google/A2UI, adaptivecards.io, Airbnb/InfoQ SDUI writeups, github.com/divkit/divkit, CopilotKit AG-UI docs.
