# Phase 8, extension surfaces, UI slots and commands: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Extensions draw A2UI surfaces in named UI slots (the status line, widgets above and below the composer),
take over the composer for custom input and dialogs, handle taps on their own surfaces without a model turn, and
register commands the user runs from the `/` sheet. The built-in status line becomes an extension.

**Architecture:** Rust stores UI slot surfaces (beside Home pins in `surfaces.db`) and streams them to Flutter, so
they show while the runtime is suspended. Taps on slot and custom-input surfaces are routed by Rust, by the owner it
recorded, to a PiDroid Durable task kind, `pidroid.ext-run`, that runs the extension's handler and parks on a signal
for each dialog; a rerun replays earlier answers. Runs pass the broker gate with a lease Rust mints, which also gives
Rust its own record of which extension a call belongs to (pid-z0h7).

**Tech Stack:** Rust (pidroid-core, rusqlite, flutter_rust_bridge 2.13), TypeScript on QuickJS (Pi Durable 1.8.0,
`@a2ui/agent` 0.3.0), Flutter (`a2ui_core` 0.10.0, `a2ui_flutter` 0.6.0).

**Spec:** `docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md` (read it in full; section
numbers below are its). Background: pi-durable README "Signals", "Sleeping and Waking Up", "Custom entries"; architecture
spec §7 (trust model).

## Global Constraints

- Works fully offline (owner decision 34).
- `surfaces.db` goes to `SURFACES_VERSION = 3`; an older file is refused with the existing "clear PiDroid's storage"
  error (`SurfaceError::Version`). No migration code.
- Slot names, exactly: `status` (stacking), `statusLine` (last-wins), `aboveComposer` (stacking), `belowComposer`
  (stacking). Limits: 8 keys per extension per slot; components plus data ≤ 32 KiB per entry; slot keys match the
  existing surface-id pattern `^[A-Za-z0-9_-]{1,64}$`; slot pushes to the app at most every 250 ms.
- The app-filled data branch is `/app`; extensions may not write under it.
- App-action catalog id: `pidroid-app`; its only function in this phase: `openModelPicker`, renderer-only,
  `requiresUserActivation: true`. Refused on chat surfaces.
- Durable names: task kind `pidroid.ext-run`, signal `pidroid.ui-answer` (schema `{ value?: unknown, cancelled: boolean }`),
  entry kind `pidroid.ext-run` (model does not see it). Run pseudo-tools: `run:<ext>/<command>` and `run:<ext>/action`.
- Extension surfaces are always drawn in `AgentContentFrame`.
- `UiSlot`/"UI slot" names only; don't rename the existing `FeedSlot` (a running tool call).
- Commit by path; never commit `runtime-js/dist`; never format generated code (frb output). CLAUDE.md rules for
  comments (no plan/task numbers or history), copy and dependencies apply. No new third-party dependencies.
- Run only the tests relevant to each task (CLAUDE.md testing cadence); the full `scripts/test.sh` and journeys run in
  the last task. Rust tests read `runtime-js/dist`: run `npm run build` in `runtime-js/` first when JS changed.

Commands used below:
- Rust: `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>` (unit tests: `--lib <filter>`).
- JS: `cd runtime-js && npm test -- test/<file>.test.mjs && npm run typecheck`.
- Flutter: `cd ui && flutter test test/<file>_test.dart && flutter analyze`; after Rust API changes,
  `cd ui && flutter_rust_bridge_codegen generate`.

## Review Focus

1. **A dialog answered after the app was killed and reopened** must return the user's answer to the right `await`,
   and earlier dialogs in the same run must not show again. Pinned in Task 8.
2. **An extension edited while its dialog is open** (the self-modification loop) must cancel the run and clear the
   dialog, not replay old answers into new code. Pinned in Task 8.
3. **A fast status-segment updater** (one update per streamed token) must not flood Flutter or the runtime. Pinned in
   Task 4.
4. **A model-drawn chat surface using `openModelPicker`** must be refused, and a slot surface's tap on it must open
   the picker without reaching JS. Pinned in Tasks 3 and 5.
5. **Two installed extensions registering the same command name** both stay runnable (`review:1`, `review:2`), and
   the one the user picks is the one that runs. Pinned in Task 9.

---

### Task 1: Rust's tool-to-extension table and lease attribution (pid-z0h7)

**Files:**
- Modify: `core/pidroid-core/src/ext/loader.rs` (beside `KnownExtensions`), `core/pidroid-core/src/agent.rs`
  (`load_version`, `hot_load`, `deactivate_now`, host fn table), `core/pidroid-core/src/broker/approvals.rs`,
  `core/pidroid-core/src/ext/proposal.rs` (`ext_propose`, `ext_edit`), `runtime-js/src/extensions.ts`
  (`installRuntimeExtension`, `uninstallRuntimeExtension`)
- Test: `core/pidroid-core/tests/ext_attribution.rs` (new), `runtime-js/test/extensions.test.mjs`

**Interfaces:**
- Produces: `pub struct ExtTools` (shared via `settings.known`'s owner, `Arc`), with
  `fn set(&self, ext: &str, version: &str, tools: Vec<String>) -> Result<(), String>` (refuses a tool another loaded
  extension owns: `"invalid: tool <t> belongs to <other>"`), `fn release(&self, ext: &str)`,
  `fn owner(&self, tool: &str) -> Option<String>`. `Broker::lease_ext(&self, token: &str, tools: &ExtTools) -> Option<String>`:
  for a `run:<ext>/...` pseudo-tool, `<ext>`; otherwise `tools.owner(lease_tool(token)?)`.
- Produces: host fn `ext_runtime_tools` `{ext, tools: string[]} | {ext, released: true}` called by
  `installRuntimeExtension` / `uninstallRuntimeExtension`.
- Produces: `fn attributed_ext(broker, tools, call: Option<&str>, claimed: Option<&str>) -> Result<String, String>`:
  with a lease, its extension (a different claim is `"CapabilityDenied: call belongs to <ext>"`); without one, the
  claim through `KnownExtensions::check`.

- [ ] **Step 1: Failing tests** in `ext_attribution.rs`: `install_reports_tools_to_rust` (after `activate`, `owner("<tool>")`
  is the extension), `reinstall_replaces_tool_row`, `deactivate_releases_tools`, `claiming_another_extensions_tool_is_refused`,
  `runtime_created_extension_reports_tools` (the mcp-http path), `ext_propose_takes_ext_from_lease` (a call whose
  lease is `propose_extension` but claims another ext is refused), `surface_apply_from_a2ui_lease_is_allowed`.
- [ ] **Step 2: Run** `--test ext_attribution`: FAIL.
- [ ] **Step 3: Implement.** In `load_version` and `hot_load`, parse the install module's return `{tools}` and call
  `ExtTools::set`; `deactivate_now` and `turn_off` call `release`. Replace the `PROPOSER` claim checks in
  `ext_propose`/`ext_edit` and the `ext != "a2ui"` check in `surface_apply` with `attributed_ext`. Comments describe
  the advisory limit (spec §3) once, at `ExtTools`.
- [ ] **Step 4: Run** the new test plus `--test ext_loader --test pidroid_surface --test approvals` and
  `npm test -- test/extensions.test.mjs`: PASS.
- [ ] **Step 5: Commit** (`(pid-z0h7)` in the message).

### Task 2: The UI slot store

**Files:**
- Modify: `core/pidroid-core/src/surfaces.rs` (`SCHEMA`, `SURFACES_VERSION`), `core/pidroid-core/src/ui/api/types.rs`
  (`UiDebugInfo.surfaces_schema` expectations), `core/pidroid-core/src/datadir.rs` (doc table)
- Create: `core/pidroid-core/src/ui_slots.rs` (store logic over the same connection)
- Test: `core/pidroid-core/tests/ui_slots.rs` (new); update `core/pidroid-core/tests/surfaces.rs` version asserts

**Interfaces:**
- Produces table `ui_slots(slot TEXT, ext TEXT, key TEXT, conversation_id TEXT NOT NULL DEFAULT '', catalog_id TEXT,
  components TEXT, data TEXT, ord INTEGER, set_ms INTEGER, PRIMARY KEY(slot, ext, key, conversation_id))` in `SCHEMA`
  (so `check_archived` covers it).
- Produces `pub enum SlotName { Status, StatusLine, AboveComposer, BelowComposer }` with `fn stacking(&self) -> bool`
  and `FromStr` from the exact spec names.
- Produces on `SurfaceStore`: `fn slot_set(&self, slot, ext, key, conversation: Option<&str>, entry: Option<SlotSurfaceIn>, ord: i64, now_ms) -> Result<(), SurfaceError>`
  (`None` deletes), `fn slot_update(&self, slot, ext, key, conversation, pointer: &str, value: Value) -> Result<(), SurfaceError>`
  (A2UI `updateDataModel` semantics, as `update_data`; a pointer under `/app` is `invalid: /app is the app's`),
  `fn slots_for(&self, conversation: &str) -> Result<Vec<SlotEntry>, SurfaceError>`, `fn slots_remove_ext(&self, ext)`,
  `fn slots_keep_only(&self, exts: &BTreeSet<String>)`.
- Resolution in `slots_for`: a conversation-scoped row overrides the global row with the same `(slot, ext, key)`;
  stacking slots return all rows ordered by `ord`, then extension load order (passed in), then key; `statusLine`
  returns the row with the newest `set_ms`.

- [ ] **Step 1: Failing tests:** `older_surfaces_db_is_refused` (version 2 file), `stacking_order_is_ord_then_load_then_key`,
  `status_line_last_wins_and_falls_back_on_clear`, `conversation_row_overrides_global`, `ninth_key_is_refused`
  (`LimitExceeded`), `entry_over_32k_is_refused`, `update_under_app_is_refused`, `remove_ext_and_keep_only_prune`,
  `archive_check_accepts_v3`.
- [ ] **Step 2: Run** `--test ui_slots --test surfaces`: FAIL.
- [ ] **Step 3: Implement**; components go through `crate::a2ui::validate_components`; catalog id must be the basic
  catalog or `pidroid-app`.
- [ ] **Step 4: Run** the same tests plus `--test export_restore` (if archives touch it): PASS.
- [ ] **Step 5: Commit.**

### Task 3: `pidroid:ui` slots API, host functions and lifecycle

**Files:**
- Create: `runtime-js/src/pidroid/ui.ts`
- Modify: `runtime-js/build-config.json` (`pidroidModules.ui`), `runtime-js/src/pidroid/modules.d.ts`,
  `runtime-js/src/entry.ts` (`pidroidBind`), `runtime-js/src/ext-test.ts` (`pidroidMock`), `core/pidroid-core/src/agent.rs`
  (host fns; cleanup in `deactivate_now`, `turn_off`, after the `load_extensions` loop), `core/pidroid-core/src/a2ui.rs`
  or the `render_ui`/pin paths (refuse `pidroid-app` on chat surfaces)
- Test: `runtime-js/test/pidroid-ui.test.mjs` (new, modelled on `pidroid-model.test.mjs`), `core/pidroid-core/tests/ui_slots.rs`

**Interfaces:**
- Consumes: Task 1 `attributed_ext`; Task 2 store.
- Produces JS (`pidroid:ui`, bound per extension): `ext`, `setSlot(slot, key, surface: {components, data?, catalogId?} | undefined, opts?: {conversationId?: string; order?: number}, context?): Promise<void>`,
  `updateSlot(slot, key, path, value, opts?: {conversationId?: string}, context?): Promise<void>`. Later tasks add
  `registerCommand` and `onAction` to the same module.
- Produces host fns `ui_slot_set {ext, call?, slot, key, conversationId?, surface?, order?}` and
  `ui_slot_update {ext, call?, slot, key, conversationId?, path, value}`, authorized as `write /ui/surfaces`
  (`Request::surface()`, default allow) via `broker.ask_until`.

- [ ] **Step 1: Failing tests:** JS `setSlot_sends_ui_slot_set`, `updateSlot_sends_path_and_value`, `PIDROID_MODULES.ui`
  lists the exports, `pidroidMock("ui")` works. Rust: `slot_set_host_fn_stores_entry`, `slot_set_claiming_other_ext_in_a_call_is_refused`,
  `deactivate_clears_slots`, `boot_drops_slots_of_unloaded_extensions`, `render_ui_with_pidroid_app_catalog_is_refused`.
- [ ] **Step 2: Run** `npm test -- test/pidroid-ui.test.mjs` and `--test ui_slots`: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the above plus `npm test -- test/pidroid-modules.test.mjs test/derived.test.mjs` and `--test render_ui`: PASS.
- [ ] **Step 5: Commit.**

### Task 4: Slots to Flutter (`watch_ui_slots`)

**Files:**
- Modify: `core/pidroid-core/src/ui/api/types.rs`, `core/pidroid-core/src/ui/api/mod.rs`, `core/pidroid-core/src/ui/app.rs`
  (`App` field, forwarding task beside `reload_home`), `ui/lib/gateway/gateway.dart`, `ui/lib/gateway/rust_gateway.dart`,
  `ui/test/fake_gateway.dart`; regenerate frb.
- Test: `core/pidroid-core/tests/ui_slots.rs`

**Interfaces:**
- Produces Rust/FFI: `UiSlotSurface { slot: String, ext: String, key: String, catalog_id: String, components_json: String, data_json: String }`,
  `UiSlots { conversation_id: String, status: Vec<UiSlotSurface>, status_line: Option<UiSlotSurface>, above_composer: Vec<UiSlotSurface>, below_composer: Vec<UiSlotSurface>, custom_input: Option<UiCustomInput> }`
  (`UiCustomInput` defined in Task 8; until then the field is always `None`), `pub fn watch_ui_slots(conversation_id: String, sink: StreamSink<UiSlots>) -> Result<(), UiError>`.
- Dart: `Stream<UiSlots> uiSlots(String conversationId)` on `Gateway`.

- [ ] **Step 1: Failing tests:** `watch_ui_slots_sees_set_and_clear`, `slot_pushes_are_throttled_to_250ms` (100 updates
  in a burst yield ≤ 5 pushes, and the last push holds the last value), `slots_show_while_agent_is_closed`.
- [ ] **Step 2: Run:** FAIL.
- [ ] **Step 3: Implement** (throttle in the forwarding task, not the store); regenerate frb.
- [ ] **Step 4: Run** the tests and `cd ui && flutter analyze`: PASS.
- [ ] **Step 5: Commit** (generated files by path, unformatted).

### Task 5: Flutter slot rendering, `/app` data and the `pidroid-app` catalog

**Files:**
- Create: `ui/lib/conversation/ui_slots.dart` (`UiSlotRow`, `UiSlotStack`), `ui/lib/app_catalog.dart`
- Modify: `ui/lib/conversation/conversation_page.dart` (status row), `ui/lib/shell.dart` (stacks around `Composer`, only
  on `ShellTab.chat` for `_current`), `ui/lib/home/surface_view.dart` (accept an extra catalog and an `/app` data map),
  `ui/lib/catalog.dart`
- Test: `ui/test/ui_slots_test.dart` (new), `ui/test/catalog_test.dart`

**Interfaces:**
- Consumes: Task 4 `uiSlots`.
- Produces: `class UiSlotRow` (shows `statusLine`, else `status` segments in one row, else `SizedBox.shrink()`);
  `class UiSlotStack({required List<UiSlotSurface> surfaces})` (each child capped at 160 dp, the stack scrolls beyond
  40% of screen height); `CatalogImplementation pidroidAppCatalog({required void Function() openModelPicker})`
  with `openModelPicker` subclassing a2ui_core's `FunctionImplementation` (`requiresUserActivation: true`); confirm the
  0.10.0 API before writing it, and stop and report to the controller if it can't host an app function.
- Produces `/app/conversation` fields, written by Flutter into every slot surface's processor whenever `UiLive.agent`
  changes: `provider`, `providerLabel`, `model`, `modelName`, `modelLabel` ("Choose model" when no model),
  `thinkingLevel`, `contextTokens`, `contextWindow`, `contextText` (`formatTokens` as today: `12k / 200k`, `–` for
  unknown), `folder`, `folderName` (last segment; empty when no folder is reported), `busy`.

- [ ] **Step 1: Failing widget tests:** `status_segments_render_side_by_side`, `status_line_replaces_segments`,
  `empty_status_takes_no_height`, `widgets_show_only_on_their_conversation_tab`, `widget_is_capped_at_160dp`,
  `app_data_binding_updates_without_a_slot_push`, `openModelPicker_opens_picker_on_tap` (no gateway call),
  `chat_surface_has_no_openModelPicker`.
- [ ] **Step 2: Run** `flutter test test/ui_slots_test.dart test/catalog_test.dart`: FAIL.
- [ ] **Step 3: Implement.** Slot surfaces are `SurfaceView(framed: true)` with strict validation; their taps go through
  `sendUiMessage` with the slot surface key (Task 7 routes them).
- [ ] **Step 4: Run** tests and `flutter analyze`: PASS.
- [ ] **Step 5: Commit.**

### Task 6: The built-in `status-line` extension; remove `ChatStatsLine`

**Files:**
- Create: `runtime-js/src/builtins/status-line/{index.ts,package.json}`
- Modify: `runtime-js/src/harness-adapter.ts` (install it in `boot()` before `Stamp`; the built-in list comment),
  `ui/lib/conversation/model_picker.dart` (delete `ChatStatsLine`, keep `showModelPicker` and `formatTokens`),
  `ui/lib/conversation/conversation_page.dart`, `ui/test/model_picker_test.dart` (rewrite around `UiSlotRow` with a
  fake status segment)
- Test: `runtime-js/test/status-line.test.mjs` (new)

**Interfaces:**
- Consumes: Task 3 `setSlot`, Task 5 `/app` fields and `openModelPicker`.
- Produces: at boot, `setSlot("status", "model", surface)` with global scope. The surface: a `Row` of a badge
  (`providerLabel`) and a `Text` bound to `folderName`, `modelLabel`, `thinkingLevel`, `contextText` in the order
  `<folder> · <model> · thinking <level> · <tokens>` (folder part only when `folderName` is non-empty); the row's
  action is `functionCall` `openModelPicker` in catalog `pidroid-app`.

- [ ] **Step 1: Failing tests:** JS `status_line_sets_model_segment_at_boot`, `segment_binds_only_app_data` (no
  per-token `updateSlot` calls); Flutter `model_picker_test.dart` cases pass against the new row.
- [ ] **Step 2: Run:** FAIL.
- [ ] **Step 3: Implement.** Use a no-tool built-in shape like `prompt-templates`.
- [ ] **Step 4: Run** `npm test -- test/status-line.test.mjs`, `flutter test test/model_picker_test.dart`, and
  `--test resources` (built-in list): PASS.
- [ ] **Step 5: Commit.**

### Task 7: Tap routing, `onAction` and the `pidroid.ext-run` runner

**Files:**
- Create: `runtime-js/src/builtins/ext-run/{index.ts,package.json}` (the task kind, signal and entry kind),
  `core/pidroid-core/src/ui_runs.rs` (pending routes and run records)
- Modify: `runtime-js/src/pidroid/ui.ts` (`onAction`), `runtime-js/src/harness-adapter.ts` and `entry.ts` (export
  `runExtension`), `core/pidroid-core/src/ui/app.rs` (`check_surface_key` accepts slot keys; `submit_ui_message`
  routes by owner), `core/pidroid-core/src/agent.rs` (`Agent::run_extension`), `core/pidroid-core/src/broker/approvals.rs`
  (`is_gated_tool_name` accepts `run:` names)
- Test: `core/pidroid-core/tests/ui_runs.rs` (new), `runtime-js/test/ext-run.test.mjs` (new)

**Interfaces:**
- Slot surface key: `slot:<slot>:<ext>:<key>` (new prefix branch beside `TOOL_KEY_PREFIX`); Rust resolves the owner
  from the store, never from the message.
- Produces Rust: `Agent::run_extension(conversation, RunRequest) -> Result<RunStarted, AgentError>` with
  `enum RunRequest { Action { ext, slot, key, action: Value }, Command { ext, command, args: String } }`; it records a
  pending route `{token, ext, pseudo_tool, conversation}` and calls JS `runExtension(conversationId, request, routeToken)`.
- Produces JS: `runExtension(conversationId, request, routeToken): Promise<{taskId: string}>` starts a
  `pidroid.ext-run` task; the task's first gate check passes `routeToken`, and Rust's `broker_check` binds the run's
  lease (`gate_with` with pseudo-tool `run:<ext>/action` or `run:<ext>/<command>`) to that task.
- Produces `pidroid:ui` `onAction(handler: (action: {name: string; context: Record<string, unknown>; slot: string; key: string}, ctx: RunContext) => Promise<void>)`.
  `RunContext` = `{ conversationId, signal: AbortSignal, ui: { notify(message, level?) } }`; Task 8 adds dialogs, Task 9
  `sendUserMessage`. Registries live in module-level maps keyed by extension, cleared by `uninstallExtension`.
- A handler that throws, or is missing, ends the run; Rust shows a snackbar notice naming the extension (reuse the
  existing notice path).

- [ ] **Step 1: Failing tests:** Rust `slot_tap_routes_to_owner_not_model`, `slot_tap_wakes_closed_agent`,
  `tap_on_unknown_slot_key_is_dropped`, `run_lease_attributes_to_ext` (Task 1's `lease_ext` gives the ext),
  `chat_tap_still_makes_a_turn`. JS `onAction_runs_once_per_tap`, `throwing_handler_ends_run_with_error`,
  `missing_handler_ends_run`.
- [ ] **Step 2: Run** `--test ui_runs`, `npm test -- test/ext-run.test.mjs`: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** those plus `--test approvals --test render_ui`: PASS.
- [ ] **Step 5: Commit.**

### Task 8: Custom input and dialogs

**Files:**
- Modify: `runtime-js/src/builtins/ext-run/index.ts` (dialog numbering, park, replay), `core/pidroid-core/src/ui_runs.rs`
  (custom input per conversation, queue, aborts), `core/pidroid-core/src/agent.rs` (`hot_load`/`deactivate_now` abort
  runs; Stop and conversation abort cancel runs), `core/pidroid-core/src/ui/app.rs` and `ui/api` (answers),
  `ui/lib/shell.dart` (custom input in the composer's place), `ui/lib/conversation/ui_slots.dart`
- Test: `core/pidroid-core/tests/ui_runs.rs`, `runtime-js/test/ext-run.test.mjs`, `ui/test/ui_slots_test.dart`

**Interfaces:**
- Produces `RunContext.ui`: `custom(surface: {components, data?}, opts?: {title?: string}): Promise<{name: string; context: Record<string, unknown>} | undefined>`,
  `select(title, options: string[]): Promise<string | undefined>`, `confirm(title, message): Promise<boolean>`,
  `input(title, placeholder?): Promise<string | undefined>` (the last three build basic-catalog surfaces and call `custom`).
- The nth dialog call uses signal key `ui-<n>` (`pidroid.ui-answer`): a stored value returns at once; otherwise JS calls
  host fn `ui_custom_show {call, n, surface}` and the phase ends asleep on that key with the request in the checkpoint;
  the wake reruns the handler from the top.
- Produces `UiCustomInput { run_id: String, ext: String, n: u32, catalog_id: String, components_json: String, data_json: String, title: Option<String> }`
  in `UiSlots.custom_input`; FFI `answer_custom_input(run_id: String, n: u32, action_json: Option<String>) -> Result<(), UiError>`
  (`None` = cancel), which reaches `harness.signal`. Custom-input taps use key `custom:<run_id>:<n>`.
- One custom input per conversation; later requests queue in order. Disabling, uninstalling or reinstalling the
  extension, Stop, or a conversation abort aborts its runs and clears their custom input.

- [ ] **Step 1: Failing tests:** JS `answers_replay_in_order_after_rerun`, `prefix_before_dialog_reruns` (documented
  behaviour), `cancel_resolves_undefined`, `select_confirm_input_return_values`. Rust `answer_after_agent_close_resumes_run`
  (close the agent while parked, answer, the run finishes with the value), `second_dialog_queues`,
  `reinstall_aborts_parked_run_and_clears_input`, `stop_cancels_runs`. Flutter `custom_input_replaces_composer`,
  `back_cancels_custom_input`.
- [ ] **Step 2: Run:** FAIL.
- [ ] **Step 3: Implement**; regenerate frb.
- [ ] **Step 4: Run** the three test sets: PASS.
- [ ] **Step 5: Commit.**

### Task 9: Commands, run rows and `sendUserMessage`

**Files:**
- Modify: `runtime-js/src/pidroid/ui.ts` (`registerCommand`), `runtime-js/src/builtins/ext-run/index.ts`
  (`sendUserMessage`, run entry), `runtime-js/src/ui-feed.ts` (`shapeEntry` case for `pidroid.ext-run`, `MESSAGE_KINDS`),
  `core/pidroid-core/src/agent.rs` (host fn `ui_commands`), `core/pidroid-core/src/ui/app.rs` and `ui/api` (`commands()`,
  `run_command`), `ui/lib/composer.dart` (`_PickKind.command`, Commands section first), `ui/lib/shell.dart`,
  `ui/lib/conversation/` (run row with approval cards, reusing the tool row's card lookup by `taskId`)
- Test: `runtime-js/test/ext-run.test.mjs`, `runtime-js/test/ui-feed.test.mjs`, `core/pidroid-core/tests/ui_runs.rs`,
  `ui/test/composer_test.dart`

**Interfaces:**
- Produces `pidroid:ui` `registerCommand(name: string, spec: {description: string; handler: (args: string, ctx: RunContext) => Promise<void>})`.
  Names match `^[a-z][a-z0-9-]{0,31}$`. The runtime reports the full list via host fn `ui_commands {commands: [{ext, name, description}]}`
  whenever it changes. An extension that only registers commands declares `tools: []` in `defineExtension` (so
  `isExtension` accepts it); the docs say so. Rust assigns clash suffixes `name:1`, `name:2` in extension load order.
- FFI: `UiCommand { id: String, label: String, description: String, ext: String }` (label is `/review` or `/review:2`),
  `pub fn commands() -> Result<Vec<UiCommand>, UiError>`, `pub fn run_command(conversation_id: String, id: String, args: String) -> Result<(), UiError>`.
- `RunContext.sendUserMessage(text: string, opts?: {deliverAs?: "steer" | "followUp"; triggerTurn?: boolean}): Promise<void>`
  admits with `requestId = "run-<taskId>-<index>"`.
- Run row: a command run writes `{kind: "pidroid.ext-run", data: {taskId, ext, command, args}}` with
  `submit({type: "write"})` when it starts; an `onAction` run writes it only before its first gate check that asks.
  Feed item shows "Ran /<label> · <ext>" with status and the run's approval cards.

- [ ] **Step 1: Failing tests:** JS `register_command_reports_list`, `send_user_message_is_deduped_on_rerun`,
  `command_run_writes_row_entry`, `action_run_writes_row_only_when_asking`, ui-feed `ext_run_entry_shapes_to_row`.
  Rust `clashing_commands_get_suffixes_and_route_correctly`, `run_command_starts_run_with_args`,
  `gated_request_in_command_asks_on_its_row`. Flutter `slash_sheet_lists_commands_first`,
  `choosing_command_runs_it_with_text_as_args`.
- [ ] **Step 2: Run:** FAIL.
- [ ] **Step 3: Implement**; regenerate frb.
- [ ] **Step 4: Run** the four test sets plus `--test ui_conversation`: PASS.
- [ ] **Step 5: Commit.**

### Task 10: Drawer waiting badge

**Files:**
- Modify: `core/pidroid-core/src/ui/api/types.rs` (`UiConversationMeta.waiting: bool`), the conversations list source
  in `core/pidroid-core/src/ui/app.rs`, `ui/lib/shell_drawer.dart`
- Test: `core/pidroid-core/tests/ui_runs.rs`, `ui/test/shell_test.dart`

**Interfaces:**
- Consumes: Task 8's custom-input record. `waiting` is true while a conversation has a custom input showing or queued.

- [ ] **Step 1: Failing tests:** Rust `conversation_meta_waiting_follows_custom_input`; Flutter `drawer_row_shows_waiting_badge`.
- [ ] **Step 2: Run:** FAIL. **Step 3: Implement**; regenerate frb. **Step 4: Run:** PASS. **Step 5: Commit.**

### Task 11: Agent docs and the example extension

**Files:**
- Create: `runtime-js/agent-docs/docs/extension-ui.md`, `runtime-js/agent-docs/examples/extensions/plan-notes/{index.ts,test.ts,package.json}`
- Modify: `runtime-js/agent-docs/docs/extensions.md` (move "Custom UI" content out; keep one paragraph and the link;
  TOC), `runtime-js/agent-docs/README.md` (link `docs/extension-ui.md`), `runtime-js/src/builtins/docs/index.ts` L15 and
  its verbatim copy in `core/pidroid-core/tests/resources.rs` (`DOCS_SECTION`), `runtime-js/src/builtins/a2ui/skill-body.md`
  (one note pointing extension authors to `docs/extension-ui.md`)
- Test: `runtime-js/test/agent-docs.test.mjs` (README links `docs/extension-ui.md`), `core/pidroid-core/tests/resources.rs`
  (`resources_installed_and_readable` lists it; a `plan_notes_example_shipped` test), example tests run by the existing
  example walkers

**Interfaces:**
- `extension-ui.md` sections: Commands; UI slots (the four slots, stacking vs last-wins, scope, limits, `/app` fields);
  Custom input and dialogs (the rerun rule: code before a dialog runs again on every wake; `sendUserMessage` is
  deduplicated for you); Taps (`onAction`); Approvals in commands and taps; App actions (`openModelPicker`); Tool views;
  Generated UI; Pinned surfaces. PiDroid's own doc: no pi-coding-agent attribution line, not in `ADAPTED`.
- `plan-notes` example: command `/plan` asks for steps with `input`, shows them as an `aboveComposer` widget and a
  `status` segment `n/m`, and a tap on a step marks it done through `onAction`.

- [ ] **Step 1: Failing tests:** the doc-link and resources tests above; the example's own `test.ts`.
- [ ] **Step 2: Run** `npm test -- test/agent-docs.test.mjs test/resources.test.mjs` and `--test resources --test ext_tests`: FAIL.
- [ ] **Step 3: Write** the docs and example.
- [ ] **Step 4: Run:** PASS.
- [ ] **Step 5: Commit.**

### Task 12: Journeys, phase-end run and close-out

**Files:**
- Modify: `ui/integration_test/app_test.dart`, `ui/integration_test/shards.txt`, `docs/testing/user-journeys.md`,
  the spec's status line, `docs/agent-memory/` (anything learned), `.tickets/`

- [ ] **Step 1: Journeys** (new `pidroidTest`s, each in `shards.txt` and in `user-journeys.md` as J58–J60):
  `status_line_extension` (the status segment shows the model and opens the picker on tap), `extension_command_dialog`
  (install `plan-notes`, run `/plan`, kill and reopen the app while the dialog is open, answer it, see the widget and
  segment), `slot_tap_on_action` (tap a step, its status changes, no model turn). Check
  `docs/agent-memory/journey-subsets.md` for dependencies.
- [ ] **Step 2: Phase-end run:** `mise exec -- scripts/test.sh` with `ANDROID_HOME` and `ANDROID_NDK_HOME` set: all
  sections pass.
- [ ] **Step 3: Emulator:** `UI_ONLY=status_line_extension,extension_command_dialog,slot_tap_on_action KEEP_GOING=1 scripts/emulator-selftest.sh ui`
  passes; `runcloud android list --json` prints `[]`.
- [ ] **Step 4: Final review** of the whole branch on the most capable model, one fix wave; deferred findings become
  tickets.
- [ ] **Step 5: Close-out:** close the plan's task tickets and the Phase 8 epic (note naming the PR), mark the spec
  done, commit, push, open the PR.
