# Extension UI via A2UI — Design Spec

**Status:** Approved design. Ready for implementation planning.

**Date:** 2026-05-30

**Phasing.** This spec describes the *complete* `urn:pidroid:catalog:v1` system. It is delivered in phases. **Phase 1** (the first implementation plan) is the thinnest end-to-end vertical: it replaces the PR #5 checklist with an A2UI vertical exercising surface creation, the data model, a `ChildList` template, `Button`-driven interaction, incremental `updateDataModel`, action routing, and reload persistence. Later phases add the remaining catalog components, local/custom functions, native input two-way binding (`autoCommit`), `checks`, overlays, and the out-of-chat slots. A feature being "deferred to a later phase" means it is part of this spec but not built in Phase 1 — it is *not* out of scope. The [Phase Roadmap](#phase-roadmap) below names the phases; the [Conformance Map](#a2ui-v09-conformance-map) records the per-feature status.

### Phase Roadmap

High-level so that, while working on any one phase, it is clear which work can be deferred (it has a named home below) versus which must be done now (it has no home and would otherwise be lost). **Ordering after Phase 1 is indicative, not contractual** — phases can be resequenced or merged as needs dictate; what matters is that every deferred capability has a named bucket. Each phase should land as working, tested software on its own. When a phase is complete, append a **Completion Summary** section to the bottom of its plan file — see the Phase 1 plan for the expected format (Success Criteria Verification table, Explicit Non-Goals Confirmed Not Shipped, Divergences from Plan, Deferred Items). The [Conformance Map](#a2ui-v09-conformance-map) is the authoritative per-feature status; this list groups its "Later phase" rows.

- **Phase 1 — Surface channel + checklist vertical.** The live surface-operation channel over Pi RPC (`createSurface`/`updateComponents`/`updateDataModel`/`deleteSurface` + `action`), the per-surface data model, `ChildList` templates, `Button`-driven interaction, and reload persistence — proven end-to-end by migrating the checklist. *Goal: an extension can drive an interactive in-chat surface with no renderer code crossing the worker boundary.* (Plan: [`2026-05-30-extension-ui-a2ui-phase-1.md`](../plans/2026-05-30-extension-ui-a2ui-phase-1.md).)
- **Phase 2 — Display-catalog breadth.** Add the read-only/layout components extensions need to compose informational surfaces: `Card`, `Image`, `Icon`, `Divider`, and the `ProgressBar` addition. *Goal: extensions can render non-interactive informational/status surfaces from the catalog.*
- **Phase 3 — Native interactive inputs + two-way binding.** Adopt `CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`, and `Slider` with silent local data-model mutation and the `autoCommit` renderer flag. *Goal: form-style input where the renderer reflects edits locally and notifies the worker, without a `Button` per change.*
- **Phase 4 — Client-side validation.** `Checkable.checks` (`{ condition, message }`) evaluated before commit, producing the `VALIDATION_FAILED` `error` handled framework-level. *Goal: surfaces give immediate validation feedback before an action reaches the worker.*
- **Phase 5 — Catalog functions.** The renderer-fixed function registry: the formatting-first subset, plus gated/opt-in side-effecting functions (e.g. `openUrl`) and `action.functionCall` for local-only actions. *Goal: data formatting and sanctioned local actions without a worker round-trip.*
- **Phase 6 — Out-of-chat placement.** Slot APIs (`ctx.ui.setWidget`/`setHeader`/`setFooter`/`custom`) and overlays (modal-style surfaces closed via `done()`/`deleteSurface`). *Goal: extension UI can live outside the chat stream and as transient overlays.*
- **Phase 7 — Theming, resize & reusable widgets.** The theming wire schema, surface resize, and the `@pidroid/widgets` package of reusable worker-side widgets. *Goal: themable, resizable surfaces and a shared widget library so extensions don't rebuild common patterns.*

On-demand components (`Tabs`, `AudioPlayer`, `Video`) are adopted into whichever phase first needs them rather than scheduled up front.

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

**Surface protocol (lowest).** The post-creation A2UI wire operations carried over Pi RPC: `updateComponents`, `updateDataModel`, `deleteSurface`. The `Surface` handle (Section 3) exposes these as `updateComponents`, `updateDataModel`, and `delete` — **exactly the three post-creation A2UI operations, 1:1, with no PiDroid-only additions.** The fourth A2UI operation, `createSurface`, is emitted by the **runtime** at placement time (Section 3 → Surface creation), not by extension code — so it is not a method on `Surface`. Overlay dismissal-with-result is *not* a `Surface` method either; it is the `done(result)` callback the runtime passes to the `ctx.ui.custom()` factory (Section 3 → Overlay), which keeps `Surface` aligned verbatim with A2UI.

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

> **Divergence from A2UI convention (intentional, schema-valid).** A2UI's own catalogs use resolvable `https://` URLs as `catalogId` (e.g. the Basic Catalog's `https://a2ui.org/specification/v0_9/catalogs/basic/catalog.json`), and the client advertises supported catalogs by id. The `catalogId` field is a plain string with no format constraint, so a URN is schema-valid. We choose a URN because PiDroid's catalog is not a published, dereferenceable document and is shared out-of-band between our own worker and renderer (single-vendor — see [Capabilities](#capabilities-omitted-inline-catalog)); a DNS-rooted URL would falsely imply a resolvable resource we don't host.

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

The Basic Catalog already covers `CheckBox` and `TextField`, so — unlike an earlier draft of this spec — they are **adopted, not additions**. `ProgressBar` is the only genuine addition the full catalog needs (Phase 1 itself uses only `Column`/`Button`/`Text`).

### Policy: when to add a catalog entry

Catalog entries live in the renderer. Adding one requires a renderer change — a PiDroid release plus equivalent work in every future frontend (Flutter, React Native). The bar is therefore high.

**Add a catalog entry only when** the component has rendering semantics that genuinely cannot be composed from existing components: a syntax-highlighted code block (needs a tokenizer at render time), a chart (needs a canvas/SVG renderer), a map, a video player.

**Do not add a catalog entry when** the component is merely awkward to compose but technically possible. A checklist is a `Column` of `Row(CheckBox, Text)` pairs. A settings form is `Column(TextField, …, Button)`. A status card is `Card(Text, Text, Button)`. Verbose composition belongs in the worker-side Widget library, not the renderer.

Most new UI capability ships as worker-side widgets in `@pidroid/widgets`, which can evolve without touching the renderer. Keeping the renderer thin and the catalog stable is what keeps the frontend portable.

### Local/custom functions (deferred past Phase 1)

A2UI catalogs may declare **functions** — named, pre-registered client-side operations (`required`, `regex`, `email`, `formatString`, `formatDate`, `formatCurrency`, `openUrl`, `and`/`or`/`not`, …). The agent references them **by name only** in two places: `functionCall` actions (`action: { functionCall: { call, args } }`) and computed bindings (`${formatDate(value:${/d}, format:'…')}`). The safety property mirrors the catalog's: **the agent can only name a registered function; it never transmits code.** Functions execute on the renderer, client-side, **fire-and-forget — the worker is not notified** (e.g. a `functionCall: openUrl` opens a URL without the extension ever hearing about it).

PiDroid's `urn:pidroid:catalog:v1` **ships no functions in Phase 1.** This is safe: confirmed against `catalog.json`, the Basic Catalog *components* do not depend on the `functions` table to render — `TextField` validation is a raw `validationRegexp` string prop, not a function reference — so a components-only catalog renders correctly. (Implementation note: if `@a2ui/web_core`'s `Catalog`/`MessageProcessor` requires a functions argument, pass an empty `[]`, not `undefined`.)

When functions are adopted in a later phase, the spec commitments are:
- **Renderer-fixed registry.** Function implementations live in the renderer alongside component implementations, versioned as part of the catalog id. Extensions may only *name* a function — never define or ship one. Adding/removing a function is a `v2` change.
- **Formatting-first, gate side-effects.** Adopt the pure formatting/derivation subset first (`formatString`, `formatNumber`, `formatCurrency`, `formatDate`, `pluralize`) — high value (client-side formatting with no round-trip), minimal security surface. Side-effecting functions (e.g. `openUrl`) are gated/opt-in and documented as bypassing the extension's `action` handler.
- **Builder support.** The worker-side action builder gains a `functionCall` variant alongside the `event` variant.

### Client-side checks (`Checkable`, deferred past Phase 1)

Every interactive component mixes in `Checkable` — an optional `checks: CheckRule[]`, each `{ condition: DynamicBoolean, message }`. A failed check on submit produces the `VALIDATION_FAILED` `error` (Section 5 → Error handling). `checks` reference the validation functions above, so they ride the same deferral: **part of `urn:pidroid:catalog:v1`, not built in Phase 1.** The renderer must not require a `checks` array to be present (it is optional); Phase 1 emits components without it.

### Capabilities (omitted; inline catalog) {#capabilities-omitted-inline-catalog}

A2UI's capability negotiation is **entirely about catalog support** and lives in *transport metadata* (A2A Agent Cards / MCP init), not the surface wire protocol. The complete v0.9 surface is small: the client advertises `supportedCatalogIds: string[]` (required) and optionally `inlineCatalogs: Catalog[]` (a catalog *defined inline* in the client's capabilities — components + functions + theme); the server advertises `supportedCatalogIds` and `acceptsInlineCatalogs: boolean` (gates whether it will read the client's inline catalogs). There are no other capability fields — it is not a general feature-flag system.

PiDroid **omits capability negotiation entirely.** We are single-vendor: the worker ("server") and renderer ("client") ship together, the catalog is pinned (`urn:pidroid:catalog:v1`), and versioning is handled by the catalog-id-as-stability-boundary design above. There is no negotiation partner — the `catalogId` on each `createSurface` *is* the implicit capability assertion, and the renderer's per-catalog registry already rejects unknown `(catalogId, type)` pairs. Conceptually PiDroid's catalog is an **inline catalog** (a non-published, out-of-band definition) that we simply never advertise over a handshake. This omission is deliberate, not an oversight.

---

## Section 3 — Worker-side API

### Surface creation (who emits `createSurface`)

A2UI has four surface operations: `createSurface`, `updateComponents`, `updateDataModel`, `deleteSurface`. `createSurface` is the only one **not** exposed to extension code. The PiDroid runtime emits it at *placement* time — when a slot is assigned (`setWidget`/`setHeader`/`setFooter`), an overlay opens (`custom`), or a registered message renderer fires for a new chat entry. The runtime generates the `surfaceId` (for in-chat surfaces, derived from the anchor entry id; for slots, from the slot+key) and attaches `PIDROID_CATALOG_ID`. By the time a factory runs, its surface already exists; the factory receives a live `Surface` handle and only ever issues *post-creation* operations.

### The Surface handle

`Surface` is the typed handle over a surface's post-creation operations plus the Pi RPC transport. All three methods map **1:1** to A2UI wire operations — there are no PiDroid-only methods:

```typescript
interface Surface {
  // A2UI updateComponents — send the surface's component list (each node keyed
  // by id; exactly one node has id "root"). Structure.
  updateComponents(components: ComponentNode[]): void

  // A2UI updateDataModel — set a value at a JSON-Pointer path in the surface's
  // data model (omit value to delete at path; path "/" replaces the whole model).
  updateDataModel(path: string, value: unknown): void

  // A2UI deleteSurface — tear down the surface.
  delete(): void
}
```

> `updateComponents` matches the A2UI wire operation name verbatim (Section 1 keeps the renderer-side "component" vocabulary). There is no extension-facing method for `createSurface` (runtime-only, above). Overlay dismissal is the `done(result)` callback (Overlay, below), not a `Surface` method.

The render convenience helper is **separate** from `Surface` — a utility layered above the protocol, not a method on the protocol boundary:

```typescript
// Constructs the full component tree and calls surface.updateComponents(). The everyday path.
function render(surface: Surface, tree: ComponentTree): void
```

Most widgets call `render(surface, tree)`. Widgets that benefit from incremental updates — a progress bar, a live result list, a checklist — call `surface.updateDataModel(path, value)` (or `surface.updateComponents(...)` for partial structural changes) directly. Overlay surfaces resolve their result through the `done()` callback (Overlay, below), never through a `Surface` method.

> Wire shapes are **confirmed** against the A2UI v0.9 Zod schemas (`renderers/web_core/src/v0_9/schema/{server-to-client,client-to-server,common-types}.ts`) and the protocol spec (`specification/v0_9/docs/a2ui_protocol.md`): every server-to-client message is `{ version: "v0.9", <op>: {...} }`. `createSurface` carries `{ surfaceId, catalogId, theme?, sendDataModel? }` — there is **no `root` field on `createSurface`** (see below). `updateComponents` carries `{ surfaceId, components: ComponentNode[] }` — a **flat array** in which exactly one node has `id: "root"` (the root is identified by that id, not by a separate field); each `ComponentNode` has an `id` plus a `component` discriminator const (e.g. `"Text"`) **as siblings of** that type's properties (flat shape `{ id, component, ...props }`, **not** a `componentProperties` wrapper), with `unevaluatedProperties: false` (stray props fail validation), and children referenced by id via a `ChildList` (never inlined). `updateDataModel` carries `{ surfaceId, path?, value? }` (the field is `value`, **not** the v0.8 `contents`; omit `value` to delete at `path`; omit `path` or use `/` for the whole model). `deleteSurface` carries `{ surfaceId }`. Data bindings are `{ "path": "<JSON Pointer>" }` placed where a literal value would go.

### The data model & how Widgets learn about input

A2UI's interaction model is rigid and deliberate, and it shapes how PiDroid Widgets are written:

- Each surface has a **client-held data model** (a JSON object). Component properties bind to it with `{ "path": "<JSON Pointer>" }` instead of a literal. A bound component re-renders reactively when the model changes.
- **Input components** (`CheckBox`, `TextField`, `Slider`, …) bind their `value` to a path and, on user interaction, write the new value to that path in the **client** model **immediately and locally — with no message to the worker.** Confirmed against the schema: `CheckBox` is `{ label, value }` only; none of the input components carry an `action`.
- **`Button` is the only component with an `action`**, and it is the *only* way a user interaction reaches the worker. A Button's action does not mutate local state; local mutation happens only through bound inputs.
- An action is `{ event: { name, context? } }` (server branch) or `{ functionCall: {…} }` (local branch, Functions §). For server events, `context` is a `Record<string, DynamicValue>` and each `{ path }` in it is **resolved against the current client model and the resolved value is sent** in the action payload.

So the worker is notified only on a Button action, and it receives exactly the values named in that action's `context`.

**PiDroid's default commit channel is the action `context` — not `sendDataModel`.** `createSurface` accepts a `sendDataModel: true` flag that makes the client attach the *entire* surface data model to every client→server message; PiDroid leaves it off and instead carries only the changed values in `context` (minimal wire traffic). `sendDataModel` is documented as an opt-in for the rare Widget that genuinely needs the whole model at once (e.g. a large form submitted in one shot). There is **no pull** — A2UI has no `getClientDataModel`/data-model request; the only way the worker sees client state is action `context` or `sendDataModel`.

**The worker holds the authoritative copy of the model.** Because it authors the initial `updateDataModel`, the worker already has the model; it applies each incremental change as actions arrive and persists the snapshot (Section 4). The client keeps its own copy for rendering. Both converge because the same deterministic change is applied on each side. If the worker rejects or adjusts a value, it emits a corrective `updateDataModel`.

#### Interactive lists: the `ChildList` template (the checklist pattern)

The idiomatic A2UI way to render a data-bound list is a `ChildList` **template** — a container whose `children` is `{ componentId, path }` rather than a static id array. The renderer instantiates the template component once per element of the list at `path`, binding each instance's props to that element. A checklist is built this way:

```jsonc
// 1. seed the model
updateDataModel("/", { items: [ {label:"Buy milk", done:false},
                                {label:"Walk dog", done:true} ] })

// 2. structure: a Column whose rows come from /items via a template
updateComponents([
  { id:"root", component:"Column",
    children: { componentId:"row", path:"/items" } },
  // template row: a Button whose child shows the label + check state
  { id:"row", component:"Button",
    child:"rowLabel",
    action:{ event:{ name:"toggle", context:{ index:"<per-instance index>" } } } },
  { id:"rowLabel", component:"Text", text:{ path:"label" } },
])
```

A tap fires `toggle` with just the row's index; the worker flips `/items/<index>/done` in its authoritative copy, emits an incremental `updateDataModel("/items/<index>/done", true)`, and persists. The check state is shown by binding (e.g. a `Text`/`Icon` reading `{ path: "done" }`); the *interaction* is the `Button`. This is the **Phase 1 design** — see the [Conformance Map](#a2ui-v09-conformance-map).

> **Why a `Button` row and not an interactive `CheckBox`?** Because `CheckBox` toggles are silent — A2UI has no on-change-to-server hook — so a button-less checklist could never notify the worker (and therefore could never persist) without diverging from A2UI. Modeling each row as a `Button` (with a bound check indicator) keeps the renderer 100% A2UI-conformant; the toggle round-trips to the worker, which owns and persists state. **Native input two-way binding** (a real `CheckBox` that mutates the client model locally for instant feedback) plus an **`autoCommit`** surface flag (the renderer auto-fires a standard action on each bound-value change so the worker still gets notified) is a documented **later-phase** option — it trades a small renderer-side addition for instant-local toggling. It is deferred, not rejected.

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

The overlay factory receives a third argument, `done(result)`; calling it resolves the returned promise and emits `deleteSurface`. `done` is a worker-side closure — the Widget computes `result` from the actions it receives, then calls `done(result)`; nothing about the promise crosses the boundary. `OverlayOptions` mirrors Pi terminal's (anchor, width, maxHeight, responsive `visible()` callback, focus management). Responsive visibility here is a *renderer-side* concern — it never round-trips to the worker.

> **Overlays do not use the A2UI `Modal` component.** A2UI's `Modal` is fully client-self-contained (`{ trigger, content }`, opened by another component, returns nothing) and cannot deliver a worker-driven open or a result. PiDroid overlays are instead a **surface placed in the `overlay` slot** (Section 4): the runtime emits `createSurface` for the overlay surface, the Widget populates it with `updateComponents`, the result arrives as an ordinary `action` from a `Button` inside, and `done(result)` resolves the promise and deletes the surface. `Modal` is reserved for a possible future client-only dialog that needs zero worker involvement.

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

Two distinct failure paths, kept separate:

1. **A2UI `error` (`VALIDATION_FAILED`).** The spec-defined `error` message is specifically a client-side validation failure — shape `{ code: "VALIDATION_FAILED", surfaceId, path, message }`, emitted when a `checks` rule or a `TextField.validationRegexp` fails on submit. PiDroid receives the full structured payload (including the human-readable `message` and the `path` to the failing field) and, because the worker maps `surfaceId → Widget`, it can name the **source extension/widget** in the diagnostic. PiDroid does not use validation in Phase 1 (Functions/`checks` are deferred), so this path is dormant until those land.

2. **PiDroid renderer fallback (internal — not an A2UI `error`).** An unknown `(catalogId, type)` pair, a malformed tree, or an unresolvable binding is a *PiDroid-renderer-internal* condition, not the A2UI `error` message. The renderer renders the `[custom: type]` fallback for that one surface (so the user sees something is wrong rather than a blank) and reports the failure to the worker over Pi RPC through PiDroid's own diagnostic channel.

In both cases the worker-side runtime **fails clear**: it logs loudly with the `surfaceId`, `path`/type, `message`, and owning extension, and surfaces the failure to the developer (dev builds may throw). It does **not** route the error to the widget, and it does **not** tear down the agent session — an isolated render failure in one surface must not destroy the whole conversation. That bounded blast radius is the specific reason this path degrades rather than hard-failing the worker.

### Theming (renderer-side, off the wire)

A2UI's theming is explicitly "a responsibility of the catalog implementation." The protocol allows an optional `theme` object on `createSurface` (typed `z.any()`), but **the reference basic-catalog renderer ignores it entirely and themes via host CSS variables** — the catalog components are not wired to consume an agent-supplied `theme`. PiDroid follows that model: since we own both the worker catalog and the React renderer, **theming is renderer-side via host CSS variables** driven by PiDroid's existing app theme (light/dark, accent). Worker Widgets do **not** emit `theme` on `createSurface` (it would be ignored); a Widget that needs to influence appearance semantically uses a component `variant` (e.g. a `Button` `variant: "primary"`), not a per-surface theme. Theme never crosses the worker→main wire. (A2UI's catalog can also declare a theme *schema* — a `$defs.theme` object naming `primaryColor` etc. — but that is a catalog-authoring concern, not a `Catalog`-constructor wire field; we don't model it.)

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

**Re-add path if needed (not committed):** If a concrete "restructure at breakpoint" use case appears, two approaches are on the table — we commit to neither now:
- *In-band, via the action protocol:* on mount/resize the renderer emits a `pidroid:resized` action carrying `{ width, height }` in `context`; the widget patches the data model with layout-affecting values (e.g. `/compact = true`) and bound components adapt. Keeps everything inside A2UI's existing action model.
- *Out-of-band:* expose viewport/breakpoint state to the worker through a separate PiDroid channel, outside the A2UI surface protocol.

The in-band approach is preferred for staying within A2UI, but the choice is deferred until the need is real.

### Decision D2 — Framework-level `error` handling, no extension-facing error API

**Decision:** A2UI's `error` client-to-server message is handled at the framework level (diagnostic + fail-clear). It is not exposed on the `Widget` interface; there is no `onError`.

**Why:** A2UI's `error` exists largely because its "agent" is often an LLM generating UI on the fly — the error feeds back so the model can regenerate a corrected tree. That loop does not apply to PiDroid: extensions are deterministic TypeScript, so a malformed tree is a code bug, not something to self-correct at runtime. Routing render errors to extension code would invite swallowing real bugs.

**Behavior:** Two separate paths (Section 5 → Error handling): A2UI's `error` is specifically `VALIDATION_FAILED { code, surfaceId, path, message }` (dormant until `checks`/validation land); PiDroid's own unknown-type/malformed-tree fallback is an internal diagnostic, not an A2UI `error`. Both surface the failure to the worker, which logs loudly with the owning extension named (resolved via `surfaceId → Widget`) and may throw in dev builds, without tearing down the agent session.

---

## A2UI v0.9 Conformance Map

How PiDroid maps to every A2UI v0.9 feature. **Status** is one of: **Phase 1** (built in the first plan), **Later phase** (in this spec, deferred), **Diverged** (intentional deviation), **Omitted** (deliberately not adopted, with rationale), **N/A — transport** (an A2A/transport concern Pi RPC handles differently). "Omitted" and "Later phase" both mean *considered and decided* — neither is an oversight.

### Protocol operations & envelope

| A2UI feature | Status | Note |
|---|---|---|
| Envelope `{ version: "v0.9", <op>: {…} }` | Phase 1 | Carried over Pi RPC instead of HTTP/SSE. |
| `createSurface` (S→C) | Phase 1 | Runtime-emitted at placement (not extension-facing). Carries `{ surfaceId, catalogId, theme?, sendDataModel? }`. PiDroid emits neither `theme` nor `sendDataModel`. |
| `updateComponents` (S→C) | Phase 1 | Flat `ComponentNode[]`; root is the node with `id:"root"` (no `root` field). |
| `updateDataModel` (S→C) | Phase 1 | `{ surfaceId, path?, value? }`. Used for the checklist model + incremental toggles. |
| `deleteSurface` (S→C) | Phase 1 | `Surface.delete()`; also the overlay close path. |
| `action` (C→S) | Phase 1 | Routed worker-side by `surfaceId → Widget`. |
| `error` (C→S) = `VALIDATION_FAILED` | Later phase | Dormant until `checks`/validation land; structured `{ code, surfaceId, path, message }` handled framework-level (D2). |
| `sendDataModel` flag | Later phase / opt-in | Default off; PiDroid uses targeted action `context` instead. Available for whole-model cases. |
| `getClientDataModel` / model pull | N/A | Does not exist in v0.9 — A2UI has no pull. Worker holds the authoritative copy instead. |

### Catalog & components

| A2UI feature | Status | Note |
|---|---|---|
| Named-type catalog, no component injection | Phase 1 | The core security property. |
| `catalogId` per surface | Phase 1 / Diverged | We use a **URN** (`urn:pidroid:catalog:v1`) where A2UI examples use resolvable URLs — schema-valid; rationale in Catalog identity. |
| `Column`, `Button`, `Text` | Phase 1 | The Phase 1 checklist vocabulary. |
| `Row`, `List`, `Card`, `Image`, `Icon`, `Divider`, `TextField`, `CheckBox`, `ChoicePicker`, `DateTimeInput`, `Slider` | Later phase | In `urn:pidroid:catalog:v1`; not exercised by Phase 1. |
| `Tabs`, `AudioPlayer`, `Video` | Later phase | Adopt when a use case needs them. |
| `Modal` | Omitted (for overlays) | Overlays use a surface in the `overlay` slot + action, not `Modal` (Section 3 → Overlay). `Modal` reserved for future client-only dialogs. |
| `ProgressBar` (PiDroid addition) | Later phase | Not in Basic Catalog; ship custom vs. read-only `Slider` is an open impl choice. |
| Theme schema (`$defs.theme`) | Omitted | Theming is renderer-side via host CSS vars (Section 5 → Theming). |

### Data model, binding & lists

| A2UI feature | Status | Note |
|---|---|---|
| Per-surface client data model | Phase 1 | Worker seeds it; worker keeps the authoritative copy. |
| `{ path }` data binding | Phase 1 | Used for the row label / check display. |
| `ChildList` template `{ componentId, path }` | Phase 1 | The checklist's row generator. |
| `ChildList` static `ComponentId[]` | Phase 1 | The default for fixed structure. |
| Input two-way binding (silent local mutation) | Later phase | `CheckBox`/`TextField`/`Slider` writing the client model locally; pairs with `autoCommit`. Phase 1 uses `Button` rows instead. |
| `autoCommit` (PiDroid renderer flag) | Later phase / Diverged | Renderer auto-fires a standard action on bound-value change so the worker is notified. Small renderer-side addition; deferred. |

### Actions & functions

| A2UI feature | Status | Note |
|---|---|---|
| `action.event { name, context? }` | Phase 1 | The toggle action; `context` carries only the changed values via `{path}` resolution. |
| Action `context` with resolved `{path}` values | Phase 1 | PiDroid's default commit channel. |
| `action.functionCall` (local) | Later phase | Part of Functions; fire-and-forget, worker not notified. |
| Catalog `functions` (formatting subset) | Later phase | Renderer-fixed registry, formatting-first (Section 2 → Functions). |
| Catalog `functions` (side-effecting, e.g. `openUrl`) | Later phase / gated | Opt-in; bypasses the extension action handler. |
| `Checkable.checks` | Later phase | Validation rules; produce `VALIDATION_FAILED`. |

### Capabilities, transport & theming

| A2UI feature | Status | Note |
|---|---|---|
| `a2uiClientCapabilities.supportedCatalogIds` | Omitted | Single-vendor; `catalogId` on each surface is the implicit assertion (Section 2 → Capabilities). |
| `inlineCatalogs` / `acceptsInlineCatalogs` | Omitted | Our catalog is conceptually an inline catalog we never advertise. |
| A2A transport metadata / Agent Cards / MCP init | N/A | PiDroid uses Pi RPC, not A2A; no handshake. |
| AG-UI event envelope | N/A | Pi RPC is our typed bidirectional channel (Appendix A). |
| Agent `theme` on `createSurface` | Omitted | Renderer-side host CSS vars instead (Section 5 → Theming). |
| Resize / viewport feedback | Omitted (re-add path noted) | No A2UI mechanism; D1 keeps two re-add options open, commits to neither. |

---

## Resolved verifications (May 2026 research)

These were open at design time and are now settled against the actual A2UI v0.9 schemas and published packages. Two small implementation-time checks remain, called out below.

1. **A2UI schema version + wire shapes — RESOLVED.** Pinned to **v0.9** (`google/A2UI`, `specification/v0_9/`). Exact shapes are recorded in Section 3's wire-shape note and Section 5's action note: every S→C message is `{ version: "v0.9", <op>: {...} }`; the C→S message key is **`action`** (not `userAction`) with `{ name, surfaceId, sourceComponentId, timestamp, context }`; component nodes use a `component` discriminator const. *Remaining check:* `@a2ui/react`'s latest published version is `0.10.0` — pin the `/v0_9` import subpath so we render the v0.9 protocol.
2. **Catalog primitive set — RESOLVED.** Verified against `specification/v0_9/catalogs/basic/catalog.json` (18 components). Corrected names folded into Section 2: `CheckBox` and `TextField` are **in** the Basic Catalog (adopted, not additions); `MultipleChoice` and `Heading` do not exist (use `ChoicePicker` variant and `Text` variant); **`ProgressBar` is the sole genuine addition.** *Remaining choice:* ship a custom `ProgressBar` vs. render a read-only `Slider` — defer to the catalog plan.
3. **React renderer — RESOLVED: adopt the official package.** `@a2ui/react` (+ `@a2ui/web_core`) is published, Apache-2.0, and has a pluggable catalog API (`Catalog` + `createComponentImplementation`). We adopt it rather than build a custom renderer. The one gating risk — React-19 peer compatibility in our Vite/Tauri build — is the **first task of the Phase 1 plan**, with a thin custom renderer over the raw operations as the documented fallback.
4. **Agent-side TS SDK — RESOLVED: none exists.** A2UI ships only Python and Kotlin agent SDKs. The worker constructs schema-conforming JSON directly via hand-authored typed builders (validated against the v0.9 Zod schemas in `renderers/web_core/src/v0_9/schema/`).

---

## Test coverage (per AGENTS.md three-layer policy)

- **Unit (vitest):** `Surface` operation construction; the `render` helper; `reconstructFromHistory`; compaction sweep; each `@pidroid/widgets` widget's tree-building and `action` handling in isolation (mock surface).

- **Playwright E2E:** this is a UI-heavy system, so the E2E layer is the acceptance gate for *visual appearance* and *user-visible behavior* — not just wire round-trips. The renderer-side unit tests confirm a given `ComponentNode[]` produces the right React tree; the E2E tests confirm the rendered tree actually looks and behaves correctly in a real browser. Coverage:

  - **Per-component rendering & interaction** — one spec per catalog component type, each driving the component through a real surface from the worker and asserting on the DOM the user sees:
    - *Layout containers* (`Row`, `Column`, `Card`): children (referenced by id via `ChildList`) render in the declared order/orientation; nesting works; `Card` chrome appears.
    - *Text variants* (`Text` with `variant` h1–h5 / body / caption): correct text content and heading level/role in the DOM.
    - *Button*: its `child` (e.g. a `Text`) renders; click dispatches the expected `action` (with `name`) back to the worker; disabled state blocks dispatch.
    - *CheckBox* (later-phase, native-binding component): bound `value` reflects the data model and re-renders on `updateDataModel`; with `autoCommit`, a toggle writes the client model locally **and** fires a standard action to the worker. (Phase 1's checklist uses `Button` rows, not interactive `CheckBox`es — see the Button/interactive-list tests.)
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
