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

**Recommended (first cut): a built-in "interactive UI" extension** that ships by
default and registers a small set of LLM-callable tools backed by the existing
[prebuilt widgets](../../agent/ui/reference.md#prebuilt-widgets). Model after the
existing default extensions (`src/extensions-default/*`, registered in
`src/agent/worker.ts`'s `OPFSResourceLoader` built-ins list). Suggested tools:

- `present_choices({ question, options[], multiple? })` → renders a tap list
  (`ChoicePicker`/buttons); routes the pick back via `pi.sendUserMessage`.
- `request_form({ title, fields[] })` → renders a `FormWidget`; returns submitted
  values.
- `show_card({ title?, body, actions?[] })` → renders a `CardWidget`.

Each tool's `execute` validates model-supplied args against its schema, then calls
`pi.sendMessage({ customType, display: true, details })` against a renderer the
extension also registers. Security posture is unchanged from A2UI's model: the
**model supplies data, the extension supplies components**; no code crosses the
boundary, and trees still flow through `flatten` + the renderer's catalog
validation.

Add `promptGuidelines` / `promptSnippet` to each tool so the agent knows when to
use them. Consider `pi.setActiveTools` gating if these should be opt-in.

**Later option (not first cut): a general `display_ui` tool** that accepts a
constrained UI description (a safe subset of the catalog as a JSON schema) and
builds the tree from the builders. More flexible, larger surface area, needs
careful schema design and validation. Defer until the bespoke-tools approach
proves insufficient.

**Rejected:** interpreting LLM free-text as components. Brittle and unsafe; the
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
| `src/agent/opfs-resource-loader.ts` | Modify | `getAppendSystemPrompt()` returns the docs pointer |
| `src/extensions-default/interactive-ui.ts` (or similar) | **Create** | Built-in UI tools (Part C) |
| `src/agent/worker.ts` | Modify | Register the built-in UI extension in the `OPFSResourceLoader` built-ins list |
| `docs/agent/ui/in-chat-ui.md` | Modify | Once Part C lands, update "Current limitations" to reflect the shipped tools |

---

## Test plan (per `AGENTS.md` three-layer policy)

- **Unit (vitest):**
  - `getAppendSystemPrompt()` returns the expected pointer (string assertion).
  - The built-in UI extension (Part C): each tool's `execute` validates args and
    emits the right `sendMessage`; each renderer builds the expected tree and its
    `onAction` routes results (mock surface, as existing
    `a2ui-*-widget.test.ts` do).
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
2. **Default-on vs opt-in for the Part C tools.** Always active, or gated behind
   a setting / `setActiveTools`? Default-on maximizes usefulness; opt-in avoids
   tool-list noise for users who never want UI.
3. **Scope of the first built-in tool set.** Start with `present_choices` only
   (smallest useful slice) and add `request_form` / `show_card` once the pattern
   is proven, or ship all three together.
