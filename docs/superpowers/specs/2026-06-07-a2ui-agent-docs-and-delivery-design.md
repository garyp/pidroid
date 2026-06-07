# A2UI Agent Docs — Bundling, Delivery & In-Chat UI Gap: Design Spec

**Status:** Proposed. Ready for implementation planning.

**Date:** 2026-06-07

**Author context:** The agent-facing documentation in
[`docs/agent/ui/`](../../agent/ui/index.md) (overview, extension-ui, in-chat-ui,
reference) was written first; this spec covers the **code changes** needed to (a)
make those docs available to the agent at runtime and (b) close the in-chat-UI
gap they describe. Per the originating task, the docs and this spec are the
deliverable now; the code changes here are to be implemented by a later agent.

**Spec references:**
[`2026-05-30-extension-ui-a2ui-design.md`](2026-05-30-extension-ui-a2ui-design.md)
(the A2UI system), `docs/dev/test-infrastructure.md` (three-layer test policy),
`AGENTS.md` (Android verification mandate).

---

## Goals

1. The agent can **autonomously read** the `docs/agent/ui/` docs at runtime,
   on-device, when a task involves displaying UI — without the user having to
   paste them.
2. Delivery follows how PiDroid already exposes Pi's own docs to the agent
   (bundled-resources mount + system-prompt pointer), so there is one consistent
   mechanism, not a new one.
3. The agent has a **first-class, out-of-the-box way to present interactive UI in
   a conversation** (use case #2), instead of requiring a bespoke per-capability
   extension.

## Non-goals

- Changing the A2UI protocol, catalog, or any rendering behaviour. The docs
  describe the system as-built; nothing here alters it.
- Shipping the docs as OPFS **skills**. See
  [Decision: bundled docs, not skills](#decision-bundled-docs-not-skills).
- Building a general "LLM emits an arbitrary component tree" capability in the
  first cut (it is discussed as a later option in
  [Part C](#part-c--agent-facing-in-chat-ui-mechanism)).

---

## Background: how docs reach the agent today

Two facts, both verified in the codebase, drive the design:

1. **Pi's own docs are bundled into the binary and served on a Rust mount the
   agent's Read tool can reach.** `src-tauri/build.rs` walks
   `node_modules/@earendil-works/pi-coding-agent/{docs,examples,README.md}` and
   emits a `PI_CODING_AGENT: &[(&str, &[u8])]` table via `include_bytes!`
   (`$OUT_DIR/bundled_resources.rs`). `BundledResourcesDriver::pi_coding_agent()`
   serves it, mounted **read-only at `/assets/pi-coding-agent`**
   (`src-tauri/src/lib.rs`). PiDroid stubs `getDocsPath()` →
   `/assets/pi-coding-agent/docs` (`src/stubs/pi-coding-agent-config.ts`), so the
   upstream system prompt's "Additional docs" pointer + topic index aims the
   agent at this mount, and the agent reads `.md` files on demand with its Read
   tool. **This is the working, idiomatic on-device mechanism.**

2. **OPFS skills do not autonomously load for the agent on-device.** The
   `<available_skills>` block in the system prompt tells the model to "use the
   read tool to load a skill's file" at its `<location>`, but skill files live in
   OPFS (`/home/user/.pi/resources/skills/...`), and the agent's Read tool routes
   through Tauri `fs_bridge`, which **rejects JS-only mounts** like
   `/home/user/.pi` (`src-tauri/src/fs_bridge.rs`: `DriverHandle::Js { .. } =>
   Err("path under JS-only mount …")`). Skills only resolve when the **user**
   types `/skill:<name>` (UI → `get_skill_content` RPC reads OPFS via the node-fs
   stub). So a skill's *description* shows in the prompt, but the agent cannot
   pull the *body*. (This is a separate bug; see
   [Part D](#part-d--related-the-skill-load-bug).)

### Decision: bundled docs, not skills

The agent-facing UI docs are delivered as **bundled docs** (mechanism 1), not
skills, because:

- It is the only mechanism that lets the **agent** (not just the user) read the
  content autonomously today.
- It matches how Pi docs already work → one mechanism, no drift.
- A single source of truth (`docs/agent/ui/`) avoids a parallel skills copy.

If `/skill:`-style discoverability is later wanted, a **thin** skill can point the
agent to read the bundled path (one line, no duplicated content) once the
skill-load bug ([Part D](#part-d--related-the-skill-load-bug)) is fixed. That is
optional and out of scope here.

---

## Part A — Bundle `docs/agent/**` onto the device

Make PiDroid's own agent docs available on a Read-reachable Rust mount, exactly
as Pi's docs are.

**Approach:** add a second bundled-resources table + mount for PiDroid docs.

1. **`src-tauri/build.rs`** — after the existing `PI_CODING_AGENT` generation,
   enumerate the repo's `docs/agent/**` tree (relative to `CARGO_MANIFEST_DIR`,
   i.e. `../docs/agent`) and emit a sorted `PIDROID_DOCS: &[(&str, &[u8])]` table
   into `$OUT_DIR/bundled_resources.rs` (reuse the existing `enumerate_bundled`
   helper). Emit `cargo:rerun-if-changed` for the tree so doc edits rebuild.
   - Bundle only `*.md` (and any future images) to keep the binary lean.
2. **`src-tauri/src/mount/drivers/bundled_resources.rs`** — add
   `BundledResourcesDriver::pidroid()` returning `Self { table:
   generated::PIDROID_DOCS }`, mirroring `pi_coding_agent()`.
3. **`src-tauri/src/lib.rs`** — register the new driver, e.g.:
   ```rust
   registry.register(
       "/assets/pidroid",
       std::sync::Arc::new(crate::mount::BundledResourcesDriver::pidroid()),
   )?;
   ```
   so the docs are served read-only at `/assets/pidroid/docs/ui/...` (preserving
   the `docs/agent/ui/...` → `docs/ui/...` relative layout, or adjust the
   enumerate prefix to taste — pick one and keep the prompt pointer in Part B
   consistent with it).
4. **`src-tauri/src/mount/snapshot.rs`** — if the snapshot/`list_mounts` test
   enumerates registered mounts (it registers `/assets/pi-coding-agent` in a
   test), add the new mount there too so the worker's mount snapshot includes it.

**Why a new mount and not reuse `/assets/pi-coding-agent`:** that driver's table
is generated from the npm package tree; PiDroid's own docs must not be written
into `node_modules`. A sibling `/assets/pidroid` mount keeps sources in the repo
and the namespaces clean.

**Alternative considered (rejected):** have the worker write the docs into the
Tauri sandbox (mount `/`) at boot via `writeOps`, so the Read tool finds them at
e.g. `/docs/...`. Rejected — it pollutes the user's working tree (cwd is `/`),
the files are mutable/deletable, and it duplicates the proven read-only
bundled-resources pattern.

---

## Part B — Point the agent at the docs

Bundling alone is invisible; the agent must be told the path + when to read it.
The upstream "Additional docs" pointer only lists **Pi's** topics, so add a
PiDroid pointer via the resource loader's append-system-prompt hook.

**`src/agent/opfs-resource-loader.ts`** — `getAppendSystemPrompt()` currently
returns `[]`; the runtime joins its result into the system prompt
(`agent-session.js` consumes `getAppendSystemPrompt()`). Return a concise,
**task-focused** pointer (A2UI as an implementation detail, per the docs' framing):

```
PiDroid rich UI: PiDroid can render interactive UI (buttons, forms, checklists,
progress, cards, panels), not just text. Read these on demand with the read tool:
- /assets/pidroid/docs/ui/extension-ui.md — when writing an extension that should
  display UI.
- /assets/pidroid/docs/ui/in-chat-ui.md — when you want to answer the user with
  interactive UI in the conversation.
- /assets/pidroid/docs/ui/reference.md — component catalog and API, referenced by
  both. Read it before composing UI.
Read the relevant file completely before implementing UI.
```

Keep the exact paths in sync with the mount/prefix chosen in Part A. Keep it
short — it is in every system prompt; the *content* stays in the files,
progressive-disclosure style.

**Test seam note:** `getAppendSystemPrompt()` is pure/string-returning, so it is
unit-testable without OPFS.

---

## Part C — Agent-facing in-chat-UI mechanism

Today the LLM can only render in-chat UI by calling a tool an extension
registered (documented in
[`in-chat-ui.md`](../../agent/ui/in-chat-ui.md#the-supported-pattern-a-tool-that-renders-ui)).
With no such extension loaded, interactive UI is unavailable to the agent. Close
that gap.

### How other A2UI implementations expose UI to the agent

This part is informed by how the wider A2UI ecosystem does it (Google ADK,
CopilotKit/AG-UI, AG2). Across all of them the **LLM itself produces the A2UI**,
constrained by a catalog — PiDroid's current "extension code builds the tree, the
LLM can only trigger it" model is the outlier. Two patterns dominate:

- **Single generic tool (Pattern B — CopilotKit/AG-UI):** one injected
  `render_a2ui` tool the model calls with the UI payload as arguments
  (`a2ui: { injectA2UITool: true }`). The catalog is a set of component
  definitions with **natural-language `description` fields injected into the
  prompt** so the model knows when to reach for each. Validation is enforced by
  the catalog schema.
- **Catalog-in-prompt, direct generation (Pattern A — ADK/AG2):** a schema
  manager (`A2uiSchemaManager.generate_system_prompt(...)`) bakes the catalog
  schema + descriptions + few-shot examples into the system prompt; the model
  emits A2UI JSON inline; the host parses and validates, with a
  **generate → validate → retry** loop (AG2's `validate_responses=True` default).

Common, load-bearing principles from the official guide and these
implementations:

1. **The catalog is the contract, and the model sees it** (components +
   per-component descriptions in the prompt). *"The `description` field tells the
   LLM when to use each component."*
2. **Keep the catalog small** — compose from a trusted set of primitives.
3. **Always validate model output against the catalog; prefer a retry loop.**
4. The flat/streaming structure is deliberately LLM-friendly; data binding lets
   the agent update state without regenerating the tree.

PiDroid already has the hard parts these rely on: a fixed catalog
(`urn:pidroid:catalog:v1`), the `flatten` step, and renderer-side catalog
validation. What is missing is the **generic emit path**.

### Recommended: a single `display_ui` tool, shipped as a default extension

**Mechanism — Pattern B.** Add one LLM-callable `display_ui` tool whose
parameters are a catalog-constrained UI description covering the **whole
`urn:pidroid:catalog:v1` catalog** — not a trimmed subset. The catalog is already
a small (~15), curated set of primitives, and the ecosystem norm (ADK,
CopilotKit) is to expose the full basic catalog and let the model compose; the
validate-and-report path below absorbs malformed output. Its `execute`
validates the model-supplied tree against the catalog, builds it via the
[`@pidroid/widgets`](../../agent/ui/reference.md#tree-builders) builders, and
calls `pi.sendMessage({ customType, display: true, details })` against a renderer
the same extension registers. Action routing (taps/submits) flows back via the
widget's `onAction` → `pi.sendUserMessage` (see
[in-chat-ui.md](../../agent/ui/in-chat-ui.md#collecting-input-back-from-the-user)).

The catalog exposure the research calls for lives entirely in the tool's
`parameters` schema + `description`/`promptGuidelines` plus the bundled
[`reference.md`](#documentation-reuse-referencemd-as-the-shared-catalog-doc) the
model reads on demand — all controllable by the extension, so **no core hook is
needed**. Add a **validate-and-report** path in `execute`: validate the args the
model passed against the catalog and, on failure, return a normal **tool-error
result** describing the violation. This is the lightweight equivalent of the
ecosystem's generate-validate-retry loop (AG2's `validate_responses=True`), and
lighter in *mechanism, not token cost*:

- **No new control flow** — reuse pi-coding-agent's existing tool-call → result →
  next-turn loop. A tool-calling model, seeing the error result, re-calls
  `display_ui` with corrected args on its own. AG2 instead builds a dedicated
  controller that re-invokes the model itself.
- **No output parsing** — the payload arrives as structured tool arguments, so we
  never extract A2UI JSON from free-text (which direct-generation loops must).
- **No runtime/harness changes** — it is ~3 lines inside one extension's
  `execute`.

Honest trade-off: the retry is **model-elective** (we report; the model decides
to retry — reliable with tool-calling models but not a hard-bounded loop unless
we add a counter) and each retry is a **visible agent turn** rather than a hidden
internal regeneration. Lighter to build and maintain, not necessarily cheaper per
retry; the visibility is arguably a feature (transparent failures).

**Delivery — a default extension, not core.** Ship it as
`src/extensions-default/display-ui.ts`, registered in `src/agent/worker.ts`'s
`builtInExtensions` list (one import + one `{ name, factory }` entry), exactly
like `web-fetch`, `todo`, and the `sample-*` widgets. Rationale:

- It needs only the **public extension API** already used by default extensions:
  `registerTool` (cf. `web-fetch`) + `registerMessageRenderer` + `sendMessage`
  (cf. `sample-progress`) + the shared builders. No privileged runtime access.
- Keeps PiDroid's core minimal (Pi spirit) and the UI-emit surface in one
  auditable, swappable module; forks can disable it or swap the catalog/prompt
  without touching core.
- It is the **canonical reference** for "let the agent emit UI," giving
  third-party extension authors a template to fork.
- Default extensions are **enabled by default**, so the out-of-the-box
  requirement (Goal 3) is met without a user install.

Security posture is unchanged from A2UI's model: the **model supplies data, the
extension supplies components**; no code crosses the boundary, and trees still
flow through `flatten` + the renderer's catalog validation — the same property
that lets *any* (even untrusted) extension render UI safely.

#### The real design work (not "which components")

The whole catalog is exposed, so the effort is in handling the component
*classes* generically and documenting the sharp edges:

- **Buttons → event routing.** The generic renderer routes every `Button` action
  to the model. Decide the contract: a tapped button's `event.name` (+ resolved
  `context`) is fed back via `pi.sendUserMessage`, so the model's next turn sees
  the choice. The model should name events meaningfully.
- **Inputs → collect-and-return.** `CheckBox`/`TextField`/`ChoicePicker`/
  `DateTimeInput`/`Slider` only matter if their values come back. The renderer
  enables [`autoCommit`](../../agent/ui/reference.md#auto-commit) and, on a submit
  `Button`, returns the surface [`snapshot()`](../../agent/ui/reference.md#the-surface-protocol)
  to the model. Define how that snapshot is delivered (e.g. a `sendUserMessage`
  with the JSON, or a `display:false` `sendMessage`).
- **`ProgressBar` is display-only.** The model can seed an initial value but can't
  animate it without subsequent `display_ui` calls that patch the data model.
  Document this so the model doesn't expect self-advancing progress.
- **Platform constraint: `Image`.** Under Android CSP (`connect-src 'none'`),
  only `data:` URLs render; remote `http(s)` images silently fail. The tool
  should reject (validate-and-report) or clearly document remote image URLs.

Also consider `pi.setActiveTools` / a setting if the tool should be opt-in to
avoid tool-list noise — but the catalog scope itself is settled: expose all of it.

### Documentation reuse: `reference.md` as the shared catalog doc

The bundled [`docs/agent/ui/reference.md`](../../agent/ui/reference.md) already
documents the full catalog, props, binding, actions, and persistence. It should
be the **single component reference for both extension authors and the
`display_ui` tool** — which is exactly the research's "the catalog + descriptions
must reach the model" principle, realized through PiDroid's existing
progressive-disclosure path (Part B points the model at it; it reads on demand)
rather than baking the whole catalog into every system prompt. Required updates
when the tool lands:

1. **Add a "component JSON shape" section to `reference.md`.** The doc currently
   presents the worker-side **TS builders** (`Text(...)`, `Row({ children })`).
   The model calling `display_ui` emits **JSON**, not TS, so add a section
   describing the component object shape the tool accepts (`{ component, ...props,
   children }` referencing the catalog) — it maps 1:1 to the builders/catalog.
2. **Single-source the catalog → tool schema + doc.** This is the chosen
   approach, and the existing catalog makes it tractable (see
   [Catalog suitability](#catalog-suitability-for-single-sourcing) below):
   - **Structure for free.** Each component already carries the **Zod schema the
     renderer validates against** (`pidroidCatalog.components`, from
     `@a2ui/react`'s `basicCatalog` + PiDroid's `ProgressBarApi`). Generate the
     `display_ui` `parameters` (Zod → JSON Schema) from those schemas, so the
     tool's accepted shape and the renderer's validation **cannot drift**.
   - **Descriptions via a PiDroid-owned overlay.** The schemas carry *no*
     natural-language descriptions and 13/14 components are upstream-owned, so the
     "when to use / what this prop means" prose lives in a PiDroid-owned overlay
     map keyed by component (and prop) name. That overlay is the **single source**
     that renders into both `reference.md`'s per-component prose **and** the tool
     schema's `.describe()` annotations — not extra work, just the doc prose in a
     structured form.
   - **Drift guard.** A unit test asserts every `PIDROID_CATALOG_TYPES` entry has
     an overlay description (mirroring the existing `basicCatalog is missing …`
     throw in `catalog.tsx`), so an upstream catalog change can't silently leave a
     component undocumented.
3. **Repoint the model.** Part B's `getAppendSystemPrompt()` pointer gains a line:
   when you intend to call `display_ui`, read `reference.md` first for the catalog
   and the JSON shape. `in-chat-ui.md` is rewritten (see File map) so `display_ui`
   is the primary path and "Current limitations" reflects what shipped.

#### Catalog suitability for single-sourcing

Findings from `src/ui/a2ui/catalog.tsx` + `@a2ui/react`, confirming the route is
practical:

- The catalog is a `Catalog` (`urn:pidroid:catalog:v1`) of 14 components:
  `ProgressBar` is PiDroid-authored (`ProgressBarApi.schema = z.object({…})`); the
  other 13 are pulled from `@a2ui/react`'s `basicCatalog.components` (a
  `ReadonlyMap<string, ComponentImplementation>`), each carrying its own **Zod
  schema**.
- Those Zod schemas **are the validation source of truth** — the renderer's
  `MessageProcessor`/`Catalog` validates props against them. So a tool schema
  derived from them is automatically consistent with what the renderer accepts.
- `PIDROID_CATALOG_TYPES` is a clean, PiDroid-owned list of the component names —
  a natural key set for the description overlay and the drift-guard test.
- **Gap:** the schemas carry no `.describe()` text (verified: descriptions are
  essentially absent across `@a2ui`), and most components are upstream-owned, so
  descriptions can't be added at the schema source — hence the PiDroid-owned
  overlay. Implication: `display_ui` needs a Zod→JSON-Schema step
  (e.g. `zod-to-json-schema`) plus a merge that layers the overlay descriptions
  onto the generated schema.

`display_ui` targets only `urn:pidroid:catalog:v1` (the trusted first-party set)
and needs none of A2UI's multi-catalog machinery. The separate question of
*extension-defined* custom components — which must register their own catalog
rather than being injected into the shared one — is settled in
[`decisions/2026-06-07-a2ui-custom-components-own-catalog.md`](../decisions/2026-06-07-a2ui-custom-components-own-catalog.md)
and is out of scope here.

**Alternatives considered:**

- *Bespoke per-capability tools* (`present_choices`, `request_form`,
  `show_card`): even simpler per tool, but multiplies tools and diverges from the
  ecosystem's single-generic-tool norm. Acceptable as an even-smaller first slice
  if `display_ui`'s schema design needs more time, but `display_ui` is the target.
- *Pattern A (catalog-in-prompt direct generation):* viable, but means parsing UI
  JSON out of assistant text and a custom validate/retry loop — more moving parts
  than letting the tool layer enforce structure, given pi-coding-agent is already
  tool-calling. Documented as the fallback, not the recommendation.
- *Building `display_ui` into core* rather than an extension: rejected — no core
  feature depends on it and it needs no privileged internals, so an extension
  keeps core minimal at no cost.
- *Interpreting LLM free-text as components:* rejected — brittle and unsafe; the
  tool boundary is the right contract.

---

## Part D — Related: the skill-load bug

Out of scope to fix here (tracked separately; flagged by the user), but recorded
so the eventual fix has context and so Part A/B are not built around a broken
assumption:

- **Symptom:** the agent cannot load any OPFS skill body; only the user's
  `/skill:<name>` works.
- **Root cause:** skill `<location>` in the prompt is an OPFS path
  (`/home/user/.pi/resources/skills/...`); the agent's Read tool routes through
  Tauri `fs_bridge`, which rejects the JS-only `/home/user/.pi` mount.
- **Fix options** (for the separate effort):
  1. Make the model's skill-load go through the same `get_skill_content` RPC the
     UI uses (reads OPFS via the node-fs stub) instead of the Read tool.
  2. Bridge OPFS reads to the agent's Read tool for the `/home/user/.pi/resources`
     subtree (read-only), so the prompt's `<location>` resolves.
  3. Seed skills onto a Read-reachable mount.
- **Interaction with this spec:** none required. If option 1/2 lands later, the
  *optional* thin-skill pointer mentioned in
  [Decision: bundled docs, not skills](#decision-bundled-docs-not-skills) becomes
  viable; the bundled-docs delivery here does not depend on it.

---

## File map

| File | Action | For |
|---|---|---|
| `src-tauri/build.rs` | Modify | Enumerate `../docs/agent/**` → `PIDROID_DOCS` table + `rerun-if-changed` |
| `src-tauri/src/mount/drivers/bundled_resources.rs` | Modify | `BundledResourcesDriver::pidroid()` |
| `src-tauri/src/lib.rs` | Modify | Register `/assets/pidroid` mount |
| `src-tauri/src/mount/snapshot.rs` | Modify | Include new mount in snapshot/tests if enumerated |
| `src/agent/opfs-resource-loader.ts` | Modify | `getAppendSystemPrompt()` returns the docs pointer (+ a "read reference.md before calling `display_ui`" line, Part C) |
| `src/ui/a2ui/catalog-descriptions.ts` (or similar) | **Create** | PiDroid-owned description overlay (component/prop → prose), keyed by `PIDROID_CATALOG_TYPES`; single source feeding both `reference.md` and the `display_ui` schema |
| `src/extensions-default/display-ui.ts` | **Create** | The `display_ui` default extension (Part C): tool + renderer. Generates `parameters` from the catalog Zod schemas (Zod→JSON-Schema) + overlay descriptions; validates the full catalog |
| `src/agent/worker.ts` | Modify | Add `display-ui` to the `builtInExtensions` list (one import + one `{ name, factory }` entry) |
| `docs/agent/ui/reference.md` | Modify | Add the "component JSON shape" section; ensure per-component prose derives from the description overlay so doc and tool schema can't drift (Part C) |
| `docs/agent/ui/in-chat-ui.md` | Modify | Once Part C lands, rewrite so `display_ui` is the primary path and "Current limitations" reflects what shipped |

---

## Test plan (per `AGENTS.md` three-layer policy)

- **Unit (vitest):**
  - `getAppendSystemPrompt()` returns the expected pointer (string assertion).
  - The `display-ui` extension (Part C): `display_ui`'s `execute` validates the
    model-supplied tree against the full catalog (and returns a descriptive tool
    error on violation, so the model can self-correct), emits the right
    `sendMessage`, and its renderer builds the expected tree and routes
    `onAction` results (mock surface, as existing `a2ui-*-widget.test.ts` do).
    Cover each component class: buttons route events, inputs return a snapshot on
    submit, and a remote `Image` URL is rejected (Android CSP).
  - **Single-source drift guard:** every `PIDROID_CATALOG_TYPES` entry has a
    description-overlay entry; the generated `display_ui` `parameters` schema
    admits exactly the catalog components (no missing/extra). Mirrors the
    `basicCatalog is missing …` throw in `catalog.tsx`.
  - Rust: `BundledResourcesDriver::pidroid()` lookup/dir-listing over a small
    fixture table (mirror existing bundled-resources tests).
- **Playwright E2E:** the built-in UI tools render and round-trip in a real
  browser (a tool-triggered choice surface appears inline; a tap routes back).
  Reuse the `a2ui-*.spec.ts` patterns.
- **Android emulator (mandatory):** this work touches `src/agent/**` and
  `src-tauri/src/**`, so per `AGENTS.md` it **must** be verified on a real
  Android WebView before reporting DONE:
  - The Read tool can read `/assets/pidroid/docs/ui/reference.md` (new mount
    served by Rust under Android, asset CSP).
  - A tool-rendered surface round-trips over real Pi RPC / MessagePort.
  - Run `npm run test:android` (full — non-bash specs are touched), not just the
    bash subset. **No emulator was available in the session that wrote this spec;
    the implementing agent must run it.**
- **Journey test:** a tool-rendered in-chat surface created in one turn, updated
  across later turns, and rebuilt after a worker restart (reconstruction).

---

## Open questions

1. **Mount prefix / path layout.** `/assets/pidroid/docs/ui/...` vs folding
   PiDroid docs under a shared `/assets` scheme. Pick one; keep Part B's pointer
   exact.
2. **Default-on vs opt-in for `display_ui`.** Always active, or gated behind a
   setting / `setActiveTools`? Default-on maximizes usefulness; opt-in avoids
   tool-list noise for users who never want UI.
3. **Interactive/stateful component contract for `display_ui`.** The catalog
   scope is settled (expose all of `urn:pidroid:catalog:v1`); the open part is how
   the generic renderer handles the component *classes*: how a button tap is fed
   back to the model, how input values are returned on submit, and how the
   `Image` Android-CSP constraint is enforced (reject vs document). See
   [Part C → The real design work](#the-real-design-work-not-which-components).

---

## References (Part C ecosystem research)

How other A2UI implementations expose UI generation to the agent — the basis for
the Part C recommendation:

- A2UI — official guide: *A2UI with any agent framework*
  (`google/A2UI`, `docs/guides/a2ui-with-any-agent-framework.md`).
- Google ADK — A2UI integration (`A2uiSchemaManager.generate_system_prompt`,
  `parse_response` + catalog `validator.validate`):
  https://google.github.io/adk-docs/integrations/a2ui/
- CopilotKit / AG-UI — single injected `render_a2ui` tool
  (`a2ui: { injectA2UITool: true }`), `createCatalog(definitions, renderers, …)`:
  https://www.copilotkit.ai/blog/build-with-googles-new-a2ui-spec-agent-user-interfaces-with-a2ui-ag-ui
- AG2 — `A2UIAgent` (system-prompt schema + few-shot, generate-validate-retry
  loop, `validate_responses=True`):
  https://docs.ag2.ai/latest/docs/user-guide/reference-agents/a2uiagent/
- A2UI v0.9 spec and project: https://a2ui.org/specification/v0.9-a2ui/ ·
  https://github.com/google/A2UI

Takeaways applied above: the LLM generates the (catalog-constrained) A2UI;
per-component descriptions reach the model (here via the on-demand
`reference.md` + the tool schema); keep the *catalog itself* small by design —
`urn:pidroid:catalog:v1` already is, so expose all of it rather than a subset;
always validate and give the model a path to self-correct.
