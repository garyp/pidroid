# PiDroid Extensions as Objects Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A PiDroid extension is a value made by `definePiDroidExtension`, registered by the runtime; the old side-effect style is turned off with a notice (ticket pid-w3eh).

**Architecture:** A new `pidroid:extension` module wraps Pi Durable's `defineExtension`; `installExtension` and `installBuiltin` read the exported object, check everything, then swap. Task 1 adds the new shape beside the old one, Task 2 moves the docs and examples, Task 3 removes the old style, so every task leaves the tree green.

**Tech Stack:** TypeScript (runtime-js, QuickJS), Rust (pidroid-core), `@earendil-works/pi-durable` 1.12.0 (`defineExtension` returns its argument, `dist/harness/define.d.ts`; `Registry.install` replaces by name, README "Extensions"). No new dependency.

**Spec:** docs/superpowers/specs/2026-12-27-extension-objects-design.md (binding), with docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md §3. Where "Departures from the spec" below differs, it says why.

## Global Constraints

- Option A: `definePiDroidExtension` takes PiDroid's keys out and passes the rest, unread, to upstream `defineExtension`.
- A refused version leaves the old one whole: its tools, commands, tap handler, providers, declarations and slots.
- An old-style extension is turned off, never loaded with parts missing. Its notice body and Settings load error are exactly `<name> was written for an older PiDroid. Ask the assistant to update it.`
- A tool-only extension (a plain Pi Durable export, named or default) keeps working.
- Its files and versions are kept. Rewriting works offline from the bundled docs (owner decision 34).
- Built-ins use the same function and object, and no field is for built-ins only (owner decision 35). Task kinds and MCP extensions stay plain.
- `package.json` and stored formats do not change.
- `INTERFACE_VERSION` 10 -> 11 (`runtime-js/src/interface-version.ts`, `core/runtime/src/bundle.rs`, `core/pidroid-core/tests/interface.pin`).
- Code comments describe the code as it is (AGENTS.md "Code comments"). No `docs/CHANGELOG.md` edit.
- No Dart text changes: the notice and load error are Rust's text, shown by `notice_card.dart` and `extensions_page.dart` as they are.

## Departures from the spec

1. **`edit_extension` refuses a turned-off extension** (`core/pidroid-core/src/ext/proposal.rs`, `ext_edit`), so §4.5's rewrite path does not work as written. Decision: with no active version, `ext_edit` copies the newest installed version whose load error is the old-style sentence. A user-turned-off extension is still refused.
2. **`registerCommand` and `onAction` stay as export names that only throw.** Deleting the exports would catch a named import (link error) but not `import * as ui` with an optional call, which would load with parts silently missing. They leave the types, the docs and the API.
3. **The re-test is triggered by the API stamp** (bundled versions and import-map hash, `derived.rs`), not by `INTERFACE_VERSION` as §4.5 says. Adding `pidroid:extension` changes the map, so every version is still re-tested.
4. **"The type is `Extension & PiDroidParts`"** is the type of the function's argument; its result is the wrapper object of §3.
5. **Declared slots need a host function** (`ui_slots_declare`): Rust checks surfaces, so only an all-or-nothing call before the registry swap keeps a refused version's predecessor whole.
6. **No 2.4.0 data-dir fixture can hold an old-style extension** (a release fixture is captured from released code and installs only `greeter`). Task 3 commits the 2.4.0 sources as their own fixture.

## Review Focus

1. An old extension that swallows the refusal (`try { registerCommand(...) } catch {}`, or `import * as ui` then `ui.onAction?.(f)`): turned off, not loaded without its command or tap.
2. A new version that is refused (bad slot surface, duplicate command): the old version's command, tap and slots still work.
3. The old version's command handler calls `setSlot` while a new version is loading: it goes through and does not mark the new version old-style.
4. A new-style extension that also exports, for its test, the same provider or `permissions` value it puts in the object: stays on.
5. A commands-only object with no `tools` array, and a `definePiDroidExtension` result exported by name with no default: the first loads; the second is refused saying to export it as default, never ignored.

---

### Task 1: The object, its loading and the built-ins (old style still works)

**Files:**
- Create: `runtime-js/src/pidroid/extension.ts`
- Modify: `runtime-js/src/extension-shape.js` + `.d.ts`, `src/extensions.ts`, `src/computed-permissions.ts`, `src/pidroid/ui.ts`, `src/pidroid/modules.d.ts`, `src/builtins/install.ts`, `src/builtins/{status-line,git,github,past-conversations,tinfoil}/index.ts`, `src/harness-adapter.ts`, `src/derived.ts`, `src/smoke.ts`, `src/ext-test.ts`, `src/entry.ts`, `build-plugin.mjs`, `build-config.json`, `src/interface-version.ts`
- Modify: `core/pidroid-core/src/agent.rs`, `src/ui_slots.rs`, `tests/fixtures/host_table.txt`, `tests/interface.pin`, `core/runtime/src/bundle.rs`
- Test: `runtime-js/test/{extensions,extension-providers,computed-permissions,status-line,derived,pidroid-modules,tinfoil,past-conversations}.test.mjs`, `core/pidroid-core/tests/ui_slots.rs`

**Interfaces (produces):**

```ts
// pidroid:extension (build-config.json pidroidModules.extension: ["ext", "definePiDroidExtension"])
export type SlotDeclaration = { slot: string; key: string; surface: SlotSurface; order?: number };
export type PiDroidParts = {
  commands?: Record<string, CommandSpec>; onAction?: ActionHandler; slots?: SlotDeclaration[];
  providers?: Provider[]; permissions?: Permissions;
};
export type PiDroidExtension = { extension: Extension } & PiDroidParts;
export function definePiDroidExtension(spec: Extension & PiDroidParts): PiDroidExtension; // no side effects
// extension-shape.js: what an entry exports, as one object. Used by extensions.ts, derived.ts and checkBuiltins.
export function extensionObjectOf(namespace: object): PiDroidExtension;
// ui.ts
export function setExtensionUi(ext: string, parts: Pick<PiDroidParts, "commands" | "onAction">): void;
export function clearExtensionUi(ext: string): void;
export function checkCommands(ext: string, commands: unknown): Map<string, CommandSpec>; // COMMAND_NAME, string description, function handler
// extensions.ts
export function installExtension(...same parameters): Promise<{ tools; providers; wraps?; warnings? }>;
export function collectProviders(name: string, providers: Provider[], ids: string[]): Provider[];
// computed-permissions.ts
export function collectComputed(ext, permissions: (Permissions | undefined)[], tools, templates, declares): Map<string, ToolPermissions>;
// builtins/install.ts
export function installBuiltin(registry, ext, pkg, object: Extension | PiDroidExtension): void;
export function declareBuiltinSlots(): Promise<void>; // the built-ins' `slots`, called at the end of `boot`
```

Host function `ui_slots_declare {ext, slots: SlotDeclaration[], remove: {slot, key}[]}` -> `null`, all in global scope, one transaction (`SurfaceStore::slots_declare`), attributed and authorized as `ui_slot_set` is with no call.

**Rules:**
- `extensionObjectOf`: a default export with an `.extension` object is a PiDroid object; a default export that is a plain extension is one with no parts; with no usable default, exactly one exported plain extension. A PiDroid object exported only by name throws `export the definePiDroidExtension result as default`. A PiDroid object's extension needs only a string `name`.
- Entries join as today; `commands` merge, a repeated command name is refused; two `onAction` are refused; `slots` concatenate, a repeated `(slot, key)` is refused; `providers` and `permissions` go to the existing collectors.
- A named `Provider` or `permissions` export is still collected in this task.
- `installExtension` order: all synchronous checks (including `checkCommands`), then `await ui_slots_declare`, then the registry swap, declarations, providers and `setExtensionUi` with no `await` between. `remove` lists the keys this name declared before and no longer does (a runtime map name -> declared keys). The host call is skipped when both lists are empty.
- `uninstallExtension` calls `clearExtensionUi` and forgets the declared keys. `forgetExtensionUi` stays until Task 3.
- `status-line` declares `slots: [{ slot: "status", key: "model", surface: SEGMENT }]`; `setStatusSegment` and its call in `boot` go, replaced by `declareBuiltinSlots().catch(...)`.
- `git`, `github`, `past-conversations`, `tinfoil` default-export `definePiDroidExtension({...fields, permissions, providers})`; their other named exports stay. Other built-ins are unchanged.
- The sandbox gets the real `definePiDroidExtension`, not a mock.

- [ ] **Step 1: Write the failing tests** (`extensions.test.mjs` unless named)
  - `define_passes_upstream_fields_through`: `definePiDroidExtension({name:"a", tools:[], tasks:[], commands:{}})` has `extension` with `tasks`, no `commands` key on `extension`.
  - `install_registers_the_object`: default object with a command and `onAction` -> `commandHandlerOf`, `actionHandlerOf` answer; a reinstall without them -> both `undefined`.
  - `a_refused_version_keeps_the_old_one`: for a bad command name, two `onAction`, and `ui_slots_declare` rejecting: old tool, command, handler and provider unchanged.
  - `a_slot_dropped_by_the_new_version_is_removed`: host call's `remove` is `[{slot:"status", key:"a"}]`.
  - `plain_extensions_still_install` (named and default), `commands_only_object_without_tools_installs`, `named_object_without_default_is_refused` (message matches `/as default/`).
  - `status_line_declares_its_segment` (`status-line.test.mjs`).
  - `ui_slots.rs`: `declare_is_all_or_nothing` (one bad surface among two: neither stored, `remove` not applied).
- [ ] **Step 2: Run** `cd runtime-js && npm test`, `cd core && cargo nextest run -p pidroid-core --features test-hooks ui_slots interface_pin`. Expected: the new tests fail.
- [ ] **Step 3: Implement** to the interfaces and rules; update existing tests to the async `installExtension` and new `installBuiltin` signature; bump `INTERFACE_VERSION` and the pin.
- [ ] **Step 4: Run** `scripts/pr-checks.sh`. Expected: all pass.
- [ ] **Step 5: Commit** "Build PiDroid extensions as objects (pid-w3eh)".

### Task 2: Agent docs, examples and test sandbox

**Files:**
- Modify: `runtime-js/agent-docs/docs/{extensions,extension-ui,how-pi-works}.md`, `agent-docs/README.md`, `agent-docs/examples/extensions/*/{index,test}.ts` (all five examples)
- Modify (only if `grep -rn "registerCommand\|onAction(\|setSlot\|export const permissions" runtime-js/src/builtins/*/*.md` finds old guidance): those skill bodies
- Test: `runtime-js/test/agent-docs.test.mjs`, `core/pidroid-core/tests/ext_tests.rs` (runs the shipped `plan-notes`)

**Interfaces (consumes):** Task 1's `definePiDroidExtension` and types.

**Rules:**
- Every example that has PiDroid parts default-exports the object; tool-only examples may keep the plain named export, and one of them says so.
- `plan-notes/test.ts` imports the default and calls `PlanNotes.commands.plan.handler` and `PlanNotes.onAction`; it still mocks `setSlot`/`updateSlot`, and tests install `PlanNotes.extension` when they need a registry.
- `extensions.md` documents `pidroid:extension` in "Available Imports", each field of §4.1, loading (§4.2), and a short section "Updating an extension written for an older PiDroid" mapping: `registerCommand` -> `commands`; `onAction` -> `onAction`; top-level `setSlot` -> `slots`; named `Provider` -> `providers`; `export const permissions` -> `permissions`; then `edit_extension`, raise `version`, `propose_extension`. That section is what the assistant works from offline.

- [ ] **Step 1: Write the failing test** `docs_describe_only_the_object_style` in `agent-docs.test.mjs`: the imports table has `pidroid:extension`; no file under `agent-docs/examples` matches `/registerCommand|export const permissions/`; `extension-ui.md` has no `registerCommand(`; `extensions.md` contains `## Updating an extension written for an older PiDroid`.
- [ ] **Step 2: Run** `npm test`. Expected: fails.
- [ ] **Step 3: Rewrite** the docs and examples.
- [ ] **Step 4: Run** `npm run build && npm test`; `cargo nextest run -p pidroid-core --features test-hooks ext_tests`. Expected: pass.
- [ ] **Step 5: Commit** "Document and demonstrate the extension object (pid-w3eh)".

### Task 3: Remove the old style; turn old extensions off and let them be rewritten

**Files:**
- Modify: `runtime-js/src/pidroid/ui.ts`, `pidroid/modules.d.ts`, `extensions.ts`, `ext-test.ts`, `entry.ts`
- Modify: `core/pidroid-core/src/ext/loader.rs`, `ext/proposal.rs`, `agent.rs`, `ui/inbox.rs`
- Create: `core/pidroid-core/tests/ext_oldstyle.rs` (add `mod ext_oldstyle;` to `tests/integration.rs`), `tests/fixtures/ext/oldstyle-2.4.0/{plan-notes,provider,permissions,top-slot}/`
- Modify: every Rust test that holds old-style sources (`grep -rln "registerCommand\|onAction\|setSlot\|export const permissions\|createProvider" core/pidroid-core/{tests,src}`; mainly `ui_runs.rs`, `ui_slots.rs`, `approved_input.rs`, `ext_loader.rs`, `ext_provider_routes.rs`, `adversarial_spend.rs`), and `runtime-js/test/{pidroid-ui,ext-run}.test.mjs`
- Test: `ext_oldstyle.rs`, `ext_edit.rs`, `ui/inbox.rs` unit tests

**Interfaces (produces):**

```ts
export function bind(ext: string, version?: string): ...;   // ui.ts: version set for installed extensions only
export function sealUi(ext: string, version: string): void; // the version finished installing
export function oldStyleUse(ext: string, version: string): string | undefined; // what it called, even if caught
export function checkExtensionStyle(name: string, version: string, namespaces: object[]): void; // exported to the sandbox
```

```rust
const OLD_STYLE_MARK: &str = "old-style extension: ";
fn old_style_reason(name: &str) -> String; // "<name> was written for an older PiDroid. Ask the assistant to update it."
```

**Detection (every message starts with `old-style extension: ` and names the replacement field):**

| Old form | Caught by |
|---|---|
| `registerCommand`, `onAction` | the export throws and records the binding's `(ext, version)`; `installExtension` refuses a recorded one |
| `setSlot` while the module loads | real binding: a binding with a `version` not yet sealed throws synchronously and records. Sandbox: `checkExtensionStyle` finds calls on the `setSlot` mock |
| named `Provider` not in `providers` | `checkExtensionStyle` and `installExtension`, one shared function |
| named `permissions` that is not the object's `permissions` | the same |

- Only `ui` is versioned: `loader.rs` resolves `pidroid:ui` from an extension to `pidroid:ui@<name>@<version>` and passes both to `pidroidBind`; mocks stay keyed by name. Running code of a sealed older version therefore never trips the refusal.
- The sandbox's `ui` mock keeps the two throwing functions (not `vi.fn`).
- Sandbox check runs after the entries evaluate and before the test file: `test:<key>` imports a generated `check:<key>` first, which imports the entries and calls `checkExtensionStyle`. So proposals and re-tests both see all five forms. Add the `resolve`/`load` rules for `check:` (sandbox only).
- Named `Provider`/`permissions` exports are no longer collected; only the object's `providers`/`permissions` are.
- `forgetExtensionUi` and its Rust call go; `actionHandlers`/`commandHandlers` are filled only by `setExtensionUi`.

**Rust rules:**
- An error text containing `OLD_STYLE_MARK` becomes `old_style_reason(name)` in `load_version`'s `Loaded::Failed` and in `retest`'s `NotPassed::Failed` (match before cutting the text). A proposal's test failure keeps the raw text, which tells the assistant what to change.
- `record_failure` adds `"oldStyle": true` to the notice detail when the reason is that sentence; `inbox.rs` then uses the reason alone as the body, title `An extension was turned off`.
- `ext_edit`: departure 1. Update its doc comment and `extension-install/index.ts`'s.

**Fixtures:** `plan-notes` is the 2.4.0 example copied verbatim (`git show v2.4.0:runtime-js/agent-docs/examples/extensions/plan-notes/<file>`; if the tag is not there yet, copy from this branch's base commit, before Task 2). `provider`, `permissions` and `top-slot` are minimal 2.4.0-style extensions, each with a test that passes under 2.4.0. `greeter` is the tool-only one.

- [ ] **Step 1: Write the failing tests**
  - `old_style_extensions_are_turned_off_after_update` (`ext_oldstyle.rs`): all four and `greeter` installed active with a stale `tests_stamp`; after `debug_retests_done`, each of the four is inactive with `load_error == old_style_reason(name)` and a notice with that body; `greeter` is active and its tool runs.
  - `an_old_style_extension_is_rewritten_and_turned_on_again`: `ext_edit` on the off `plan-notes` copies the fixture into the draft; overwrite it with the bundled new example at version `1.1.0`; propose and approve; it is active and `/plan` is in the command list.
  - `edit_unknown_and_turned_off` (`ext_edit.rs`): unchanged, still refuses a user-turned-off one.
  - `a_proposal_in_the_old_style_fails_its_tests_naming_the_field`: the card/tool result text contains `commands`.
  - `runtime-js`: `old_calls_refuse_even_when_caught`, `namespace_optional_call_is_refused`, `top_level_setSlot_is_refused_and_names_slots`, `sealed_older_version_may_setSlot_while_a_new_one_loads`, `same_value_exported_by_name_is_accepted`, `named_provider_alone_is_refused`.
- [ ] **Step 2: Run** `npm test`; `cargo nextest run -p pidroid-core --features test-hooks ext_oldstyle ext_edit`. Expected: fail.
- [ ] **Step 3: Implement** the detection table and the Rust rules.
- [ ] **Step 4: Rewrite** the old-style sources in the existing Rust and JS tests (commands/`onAction` into the object, top-level `setSlot` into `slots`, named exports into the object). Keep each test's assertion; drop only `forgetExtensionUi` use.
- [ ] **Step 5: Run** `scripts/pr-checks.sh`, then the plan-notes emulator journey in `ui/integration_test/app_test.dart` (the change touches what it drives; see docs/agent-memory/journey-subsets.md). Expected: pass.
- [ ] **Step 6: Ticket the release note** with `scripts/tk` (tickets skill; tag `release-2-5`): the 2.5.0 notes name the break ("extensions written for an older PiDroid are turned off; ask the assistant to update them"), and `docs/release/checklist.md` changelog time picks it up.
- [ ] **Step 7: Commit** "Turn off extensions written in the old style (pid-w3eh)".
