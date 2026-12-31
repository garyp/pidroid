# Settings pages defined by extensions: implementation plan (pid-h045)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** An extension can have its own page under Settings → Extensions, drawn by the app, and can declare the
documents it keeps so that the user can delete them with it.

**Architecture:** A page is the extension's surfaces in a new UI slot, `settings`, kept in the existing `ui_slots`
table. Opening the page or tapping on it makes Rust call the extension's handler directly in the runtime, under a
lease that grants nothing, with no conversation, Durable task or chat row. Documents are declared in `package.json`;
Rust records their kinds and asks the runtime to retire them through Pi Durable.

**Tech stack:** Rust (`core/pidroid-core`), TypeScript on QuickJS (`runtime-js`), Pi Durable 1.12.0, Flutter (`ui`),
a2ui_flutter 0.8.0, flutter_rust_bridge 2.13. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md` ("the design"). Its amendment of
2026-12-29 ("the amendment") wins where they differ. Card rules:
`docs/superpowers/specs/2026-12-29-waiting-on-you-design.md`, section 3.7.

**Scope (2.7.0):** build step 1 of the design, and the whole amendment.

**Not in scope:**

- `askAddress` and `askFile`: pid-oe8z, 2.8.0.
- `openReview`: it needs `pidroid:review` (pid-1m5w), which is open and has no code on `main`. It is added with that
  ticket.
- The Skills page: pid-a55s.

## Changes to the design

`main` has moved, and reading the code settled the design's three "Not verified" items.

| # | Point | What the code does | Choice |
|---|---|---|---|
| 1 | Idle suspension (section 11) | `App::suspend_locked` needs `agent.try_write()`, and a page call holds the read side. So suspension never kills a page call. But a page call that waits on a card, with the app in the background, makes suspension answer `Busy` and retry for ever, with the wakelock held. | A page call does not keep the phone awake. When a suspension is due, page calls **waiting on an unanswered card** are cancelled first; the card and its notification go with them, and the page says "This stopped because PiDroid went to the background. Try again." with Retry. A call whose card was answered is not cancelled: suspension waits for it. Fetches the user starts (pid-oe8z, pid-ye08) take `awake.hold()` instead. |
| 2 | Typed text across a data update (section 11) | It is lost: `SurfaceView.didUpdateWidget` unloads and reloads whenever `surface` changes. | When only the data changed, send `updateDataModel` for the paths that changed. The text stays unless the extension writes that field's own path. |
| 3 | A card with no conversation (section 11) | It works: `ui-open:` approvals already have none, show in the Inbox, and offer once or always. | Reuse `ApprovalCard` on the page and in the Inbox as they are. |
| 4 | One name for the lease and the card (5.2) | The waiting-on-you design, written later, gives each handler run its own task id. | Task id `settings:<16 random hex digits>`, tool name `settings:<extension>`. The page finds its cards by the tool name. |
| 5 | Cancelling a handler | Ending the lease stops what the handler may do, not the handler. | One more runtime export, `cancelHandler(callId)`, which aborts `page.signal`. |
| 6 | Where slots are stored | The ticket's note says the 128 KiB limit protects the policy database. Slots are in `surfaces.db`. | See "The 128 KiB limit" below. |
| 7 | Reserving `pidroid` and `pi` (amendment) | `is_reserved_name` also turns off and hides an extension already installed. | A separate check, only for a name that is not installed yet. An installed extension of that name keeps working and can be updated, but may not declare documents. |
| 8 | "With the manifests it already stores" (amendment) | A version's manifest row is deleted with that version, so its kinds would be lost. | A small table keeps every kind an extension ever declared. |
| 9 | A built-in's documents | Built-ins' manifests reach Rust through `derive_static`, and no built-in declares a document. Built-ins cannot be deleted. | Left to pid-a55s, the first one that needs it. |
| 10 | Cleanup "after its runs have ended" | A tool call of the extension may outlive turning it off. | Retire at once only when no tool call, run or page handler is live. Otherwise the request waits for the next start. |

### New surface

For the architect's yes or no, and for the "New surface" heading of the PRs. **Bold: not in the design's or the
amendment's list.**

- UI slot `settings`, with a 128 KiB entry limit.
- Extension object key `settings: { onOpen?, onAction? }`, and the type `SettingsContext`.
- Catalog `pidroid-settings`, with the function `openUrl`.
- Manifest key `pidroid.documents`: a map from kind to `{ title?, schema? }`.
- Names `pidroid` and `pi` refused for a new extension.
- Stored in `policy.db`: declared kinds (`ext_documents`) and waiting cleanups (`document_cleanups`).
- Runtime exports `runSettings` and `retireDocuments`, and **`cancelHandler`**.
- UI API: `watchSettingsPages`, `watchSettingsPage`, `runSettingsPage`, `closeSettingsPage`,
  **`deleteExtensionDocuments`** (the rollback banner's button), a flag on `deleteExtension`, and **a `documents` field
  on `UiExtension`**.

There is no new host function, module, permission, verb or grant kind, so `INTERFACE_VERSION` stays 14. If a task finds
that it needs one, stop and ask the architect.

### The 128 KiB limit

An extension is untrusted, so what it may store and send needs a bound (owner decision 40).

- **What it protects:** the size of `surfaces.db`, and the memory and time of one message to the app. The app receives
  the whole page each time it changes, at most four times a second. With 8 keys the most is 1 MiB for each extension.
- **Why 128:** one list row (title, detail line, button) written as plain components is about 525 bytes, so the
  other slots' 32 KiB holds about 60 rows, and 128 KiB about 250. With a template and bound data a row is about
  175 bytes, so 128 KiB of data holds about 750. A longer list should use a template, or show part of itself. These
  sizes were calculated from sample JSON, not taken from a device.
- **Still to measure:** Task 2 times a 128 KiB page on an emulator. If one update takes over 100 ms from the store to
  the drawn frame, bring the number to the architect before merging.

## Global Constraints

- One `settings` entry is at most 128 KiB; other slots keep 32 KiB. At most 8 keys per slot. One `updateSlot` value is
  at most 64 KiB, as today.
- The `settings` slot takes the basic catalog and `pidroid-settings`, which is its default. Every other slot refuses
  `pidroid-settings`, and `settings` refuses `pidroid-app`.
- A settings lease grants nothing. Only the user's saved grants and denies apply.
- Page handlers have no dialogs, `notify` or `sendUserMessage`.
- A document kind begins with `<extension name>.`. Rust checks that when it reads the manifest and again before it asks
  for a retire.
- The schema in a manifest is stored and never enforced.
- Turning an extension off, or updating it, never deletes its documents.
- `policy.db` gets one migration, from 2.6.0's version 23 to 24. If another 2.7.0 change has already made 24, add to
  the same batch.
- Comments describe the code as it is: no task numbers, ticket ids or history. `docs/CHANGELOG.md` is not edited.
- Commit by path. Never format generated code; run `rustfmt` on `frb_hidden` files by hand.
- Before each merge run `scripts/pr-checks.sh`.
- Each implementer invokes `superpowers:test-driven-development` before writing code and
  `superpowers:verification-before-completion` before reporting; each PR lists the skills used. If the Skill tool does
  not know one, read its `SKILL.md` in full (`CLAUDE.md`, "Superpowers skills").

## Review Focus

1. **A handler that ignores its abort signal** and calls `page.commit` or `setSlot` after the user left or the extension
   was deleted. It must fail, and must not bring back a deleted document. Tests in Tasks 1 and 3.
2. **An obscured `TextField` that is not obvious:** `variant` bound to data, or the field added later by a second
   `setSlot`. Test in Task 1.
3. **A page call while the runtime restarts or suspends:** no card or lease is left behind, and the page shows Retry
   rather than a spinner. Test in Task 1.
4. **Typing in a field while a slow `onOpen` keeps updating the list** below it. Test in Task 2.
5. **Deleting an extension with its settings, then installing one of the same name before the cleanup ran.** The new
   one must start clean, and must not lose what it then saves. Test in Task 3.

---

## Product conditions (2026-12-31)

- Suspension cancels only a page call with an unanswered card. Its card and notification are removed, and the page
  shows "This stopped because PiDroid went to the background. Try again." with Retry. An action answered before the
  app was left is not lost. Tests: Task 1 (an answered call survives a suspension attempt), Task 2 (the line).
- When saved settings cannot be removed at once, the delete result says "Its saved settings will be removed the next
  time PiDroid starts." (Task 4). Installing the same extension before that restart starts it without the old
  settings, and the next start does not remove what it then saved (Task 3).
- Acceptance shots (Task 5): a page, an action with its approval, the cancelled action with Retry, and the delete with
  "Also delete its saved settings" removed at once and removed at the next start.

---

## Architect's changes (2026-12-31)

The architect approved the new surface and the design changes, with these. They win over the task text below.

1. **Waiting cleanups follow the documents on restore** (Task 3). `document_cleanups` is kept when a restore leaves
   Conversations alone, and taken from the backup when it restores Conversations, so a backup made between a delete
   and the next start does not bring the deleted settings back for good. Add a test for exactly that backup. This
   replaces "dropped on a restore".
2. **One list of handler-call prefixes** (Task 1), owned beside `handler_call.rs`, used by `is_gated_tool_name`,
   `ext_of_tool`, the check that refuses a JS `broker_check`, and `asks::has_task`. A new kind of call adds one entry.
3. **One function takes the agent's write lock** in `app.rs` (Task 1). It cancels page calls first, and every place
   that needs the lock uses it.

Also add the 128 KiB limit to the limits table of `docs/superpowers/specs/2026-12-29-limits-from-the-environment.md`
(Task 2, after the emulator measurement).

---

## Files and what each is for

| File | Responsibility |
|---|---|
| `core/pidroid-core/src/ui_slots.rs` | The slot, its limits, catalogs and the obscured-field check |
| `core/pidroid-core/src/agent/handler_call.rs` (new) | Calling a JS handler with no conversation: lease, cancel, end. Knows nothing about settings |
| `core/pidroid-core/src/agent/settings_page.rs` (new) | Page rules on top of it: one tap at a time, leave, turn off |
| `runtime-js/src/runs/handler-call.ts` (new) | The JS half of a handler call |
| `runtime-js/src/pidroid/settings.ts` (new) | `SettingsContext` and `runSettings` |
| `core/pidroid-core/src/ext/documents.rs` (new) | Reading declarations, the two tables, waiting cleanups |
| `runtime-js/src/core/documents.ts` (new) | `retireDocuments` |
| `ui/lib/settings/extension_settings_page.dart` (new) | The page |
| `ui/lib/settings/settings_catalog.dart` (new) | Catalog `pidroid-settings` |

**The seam for pid-ye08.** That ticket needs the same no-conversation call: lease `publish:<extension>`, an empty lease
for its plan step, and a user job's lease for its send step. So `handler_call.rs` and `handler-call.ts` take the lease
and the export name from the caller and hold no settings rule. If pid-ye08 merges such a module first, use it and
drop these two files from Task 1. Agree the names with that thread before starting Task 1.

---

### Task 1: The slot and the handler call (Rust and JavaScript)

**Files:**
- Create: `core/pidroid-core/src/agent/handler_call.rs`, `core/pidroid-core/src/agent/settings_page.rs`,
  `runtime-js/src/runs/handler-call.ts`, `runtime-js/src/pidroid/settings.ts`
- Modify (Rust, in `core/pidroid-core/src/`): `ui_slots.rs`, `agent.rs`, `broker/approvals.rs`, `asks/mod.rs`, `app.rs`
- Modify (JS, in `runtime-js/src/`): `pidroid/extension.ts`, `pidroid/ui.ts`, `pidroid/modules.d.ts`, `extensions.ts`,
  `core/install.ts`, `entry.ts`
- Test: `core/pidroid-core/tests/ui_slots.rs`, `core/pidroid-core/tests/settings_page.rs` (new; list it in
  `tests/integration.rs`), `runtime-js/test/pidroid-ui.test.mjs`, `runtime-js/test/settings.test.mjs` (new)

**Interfaces:**
- Consumes: `Broker::gate`, `Broker::cancel_task`, `Agent::call`, `withCancel`, `bindCall`, `bindSignal`, `vfsEnv`,
  `harness.commit`, `harness.snapshot`.
- Produces, in Rust:

```rust
// agent/handler_call.rs
/// A lease for one handler call with no conversation. Dropping it ends the lease and withdraws its cards.
pub(crate) struct HandlerLease { /* broker, task, lease */ }
impl HandlerLease {
    /// `prefix` names the kind of call (`settings:`); the task id is it and 16 random hex digits.
    pub(crate) fn open(broker: &Arc<Broker>, prefix: &str, tool: &str) -> Result<Self, AgentError>;
    pub(crate) fn task(&self) -> &str;
    pub(crate) fn lease(&self) -> &str;
}
pub(crate) enum HandlerEnd { Done(serde_json::Value), Failed(String), Cancelled }
/// Calls runtime export `export` with `[call_id, lease, ...args]` until it ends or `cancel` turns true, which aborts it.
pub(crate) async fn call_handler(
    agent: &Agent, call_id: &str, lease: &str, export: &str,
    args: Vec<serde_json::Value>, cancel: tokio::sync::watch::Receiver<bool>,
) -> HandlerEnd;

// agent/settings_page.rs
pub const SETTINGS_PREFIX: &str = "settings:";
/// The live page calls. In `AgentConfig`, shared like `awake`, so the app and the agent see the same ones.
#[derive(Clone, Default)]
pub struct SettingsCalls(/* .. */);
impl SettingsCalls {
    pub fn cancel_ext(&self, ext: &str);
    pub fn cancel_all(&self);
}
pub struct SettingsRun { pub error: Option<String>, pub saved_by_newer: bool }
impl Agent {
    /// `onOpen` with `action` `None`, else `onAction`.
    pub async fn run_settings(&self, ext: &str, action: Option<SettingsAction>) -> Result<SettingsRun, AgentError>;
}
pub struct SettingsAction { pub key: String, pub action: serde_json::Value }

// surfaces store (ui_slots.rs)
pub fn settings_exts(&self) -> Result<Vec<String>, SurfaceError>;
pub fn settings_of(&self, ext: &str) -> Result<Vec<SlotEntry>, SurfaceError>;
```

- Produces, in JS:

```ts
// pidroid/settings.ts
export interface SettingsContext {
  context: Context;
  signal: AbortSignal;
  env: ExecutionEnv;                    // the type vfsEnv returns; working folder /workspace
  snapshot: Harness["snapshot"];        // the caller's context argument is not needed: bound to `context`
  commit: Harness["commit"];
}
export interface SettingsHandlers {
  onOpen?(page: SettingsContext): void | Promise<void>;
  onAction?(action: { key: string; name: string; context: Record<string, unknown> }, page: SettingsContext): void | Promise<void>;
}
export function runSettings(callId: string, lease: string, ext: string, action: unknown): Promise<null>;

// runs/handler-call.ts
export function runHandler<T>(callId: string, lease: string, run: (context: Context, signal: AbortSignal) => Promise<T>): Promise<T>;
export function cancelHandler(callId: string): void;
export function liveHandlers(): number;
```

Export `runSettings` and `cancelHandler` from `entry.ts`.

- [ ] **Step 1: Write the failing slot tests** in `ui_slots.rs`:

```rust
// settings_slot_takes_128_kib_and_others_32: 128 KiB accepted in `settings`; one byte more refused, the error naming
//   the slot and 128 KiB; 33 KiB in `status` still refused.
// settings_slot_has_no_conversation: a `conversationId` is refused; two keys stack in load order.
// settings_slot_catalogs: default is `pidroid-settings`; basic accepted; `pidroid-app` refused; `pidroid-settings`
//   in `above-composer` refused.
// settings_slot_refuses_obscured_text_fields: `variant: "obscured"` refused in declare and in set; `variant` bound to
//   a path refused; `variant: "longText"` accepted; the same field in `above-composer` still accepted.
// chat_never_sees_settings: `slots_for(conversation, order)` returns no `settings` entry; `settings_of("a")` returns
//   only a's; `settings_exts()` names each extension once.
```

- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test integration -E 'test(ui_slots)'`.
  Expected: the new ones fail with `unknown slot`.
- [ ] **Step 3: Add the slot.** `SlotName::Settings` (`"settings"`); a per-slot `max_entry_bytes(self) -> usize`; the
  field check beside `check_entry`. A `variant` that is not a literal string is refused, because it could become
  `obscured` later. The default catalog is chosen by slot in `SlotSurfaceArg::into_surface`. No schema change.
- [ ] **Step 4: Run them again.** Expected: pass.
- [ ] **Step 5: Write the failing handler tests.** In `settings_page.rs`, with a small installed test extension:

```rust
// opening_runs_on_open_with_a_lease_that_grants_nothing: a fetch without a saved grant raises an approval whose
//   tool is `settings:<ext>`, whose task id starts `settings:`, with no conversation; an Allow lets it finish.
// a_saved_allow_and_a_saved_deny_apply: no card for either.
// leaving_cancels_and_withdraws_the_card: after cancel_ext the approval is not pending, the Inbox is empty, and the
//   handler saw `signal.aborted`.
// a_second_tap_waits_its_turn_out: a tap while one runs is refused with "This page is busy." and starts nothing.
// turning_off_or_replacing_cancels: deactivate, and activating another version, both end the call.
// a_failing_handler_reports_its_text: error is the thrown message; stored surfaces are unchanged.
// an_extension_that_did_not_load_reports_why: error is its load error, not "no handler".
// a_newer_document_is_flagged: a handler that opens a version 3 document as version 2 gives saved_by_newer == true.
// a_restart_ends_the_call: restarting the runtime under a waiting call returns an error and leaves no lease or card.
// suspension_cancels_a_waiting_page_call: with no UI attached, one chat call waiting on a card and one page call
//   waiting on a card, the app suspends; the chat's card is still there and the page's is gone.
// leftovers_go_at_the_next_start: a stored `settings:` approval and its ask are gone before extensions load.
// js_cannot_claim_a_settings_call: `broker_check` for tool `settings:x` from JS is refused, as `run:x` is.
```

  In `settings.test.mjs`:

```js
// "a page context has context, signal, env, snapshot and commit, and nothing else"
// "env starts in /workspace"
// "commit throws once the call is cancelled, even when the handler ignores the signal"
// "setSlot under a cancelled call is refused"
// "an extension without onOpen opens without an error; a tap without onAction fails by name"
// "a settings key that is not an object of functions is refused at install"
// "cancelHandler with an unknown id does nothing"
```

- [ ] **Step 6: Run both sets.** `npm test` in `runtime-js`, and nextest with `-E 'test(settings_page)'`. Expected:
  fail, since `runSettings` does not exist.
- [ ] **Step 7: Implement the call.**
  - `HandlerLease` mints with `gate` and no requests, and calls `cancel_task` when dropped (the `UserJob` pattern in
    `broker/job.rs`).
  - `is_gated_tool_name` and `ext_of_tool` accept `settings:<ext>`; the JSON check that refuses `run:` from JS refuses
    `settings:` too; `asks::has_task` is false for the prefix.
  - `call_handler` waits on the call and on `cancel`. On cancel it drops the lease first, then calls `cancelHandler`.
  - At most one `onOpen` and one tap per extension. A new `onOpen` cancels the earlier one.
  - `turn_off` and `activate_locked` call `cancel_ext` first. Every place in `app.rs` that takes the agent's write lock
    calls `cancel_all` first; `suspend_locked` does so only once `may_suspend` holds.
  - The start sweep ends tasks with the `settings:` prefix before extensions load.
  - In JS, `runHandler` uses `withCancel`, `bindCall` and `bindSignal`, as `runs/lifecycle.ts` does. `page.commit`
    checks the signal before it calls the harness.
- [ ] **Step 8: Run both sets again,** and the existing `ui_runs`, `ui_inbox`, `approvals` and `adversarial_approvals`
  tests. Expected: pass.
- [ ] **Step 9: Commit.** `Add the settings slot and page handlers (pid-h045)`.

---

### Task 2: The page in the app

**Files:**
- Create: `ui/lib/settings/extension_settings_page.dart`, `ui/lib/settings/settings_catalog.dart`
- Modify: `core/pidroid-core/src/ui/app.rs`, `ui/api/mod.rs` and `ui/api/types.rs` in `core/pidroid-core/src/`,
  the generated bridge (`flutter_rust_bridge_codegen generate`), `ui/lib/gateway/gateway.dart`,
  `ui/lib/gateway/rust_gateway.dart`, `ui/lib/settings/extensions_page.dart`, `ui/lib/settings/settings_page.dart`,
  `ui/lib/home/surface_view.dart`
- Test: `core/pidroid-core/tests/settings_page.rs`, `ui/test/settings/extension_settings_page_test.dart` (new),
  `ui/test/extensions_page_test.dart`, `ui/test/ui_slots_test.dart`, `ui/test/fake_gateway.dart`

**Interfaces:**
- Consumes: Task 1's `run_settings`, `SettingsCalls`, `settings_exts`, `settings_of`; `declaredSecrets()`, `inbox()`,
  `ApprovalCard`, `DeclaredSecretCard`, `AgentContentFrame(capped: false)`.
- Produces:

```rust
pub struct UiSettingsPageRow { pub ext: String, pub builtin: bool, pub version: String }
pub struct UiSettingsPage { pub row: UiSettingsPageRow, pub surfaces: Vec<UiSlotSurface> }
pub struct UiSettingsRun { pub error: Option<String>, pub saved_by_newer: bool }
pub async fn watch_settings_pages(sink: StreamSink<Vec<UiSettingsPageRow>>) -> Result<(), UiError>;
/// `None` once the extension has no page.
pub async fn watch_settings_page(ext: String, sink: StreamSink<Option<UiSettingsPage>>) -> Result<(), UiError>;
/// `onOpen` without `message`, else `onAction`. Returns when the handler ends.
pub async fn run_settings_page(ext: String, message: Option<UiRendererMessage>) -> Result<UiSettingsRun, UiError>;
pub async fn close_settings_page(ext: String) -> Result<(), UiError>;
```

```dart
class ExtensionSettingsPage extends StatefulWidget {
  const ExtensionSettingsPage({super.key, required this.gateway, required this.ext});
}
// SurfaceView gains: final Future<void> Function(UiRendererMessage message)? onMessage;  (null: the gateway's)
```

- [ ] **Step 1: Write the failing Rust tests** in `settings_page.rs`:

```rust
// pages_are_listed_while_suspended: both watches answer from the store with the agent closed; built-ins included.
// opening_a_page_starts_a_suspended_agent
// a_tap_must_name_an_entry_of_that_page: a surface key of another extension, or a key not stored, runs nothing.
// send_ui_message_refuses_a_settings_key: only run_settings_page runs a page's handlers.
// closing_ends_the_call: run_settings_page returns and the card is gone.
```

- [ ] **Step 2: Run them, implement the API, and run them again.** The watches follow `slots_tick`, at most 4 a second,
  as `watch_ui_slots` does. An unknown extension gives `None`, not an
  error, because a refused watch is an unhandled error in Dart. The owner of a tap comes from Rust's store, never from the message. Then regenerate the
  bridge.
- [ ] **Step 3: Write the failing widget tests:**

```dart
// extension_settings_page_test.dart
// 'the header names the extension and says shipped with PiDroid or installed, with its version'
// 'Manage extension opens the extension\'s card'
// 'stored surfaces show before onOpen ends'
// 'a failed onOpen shows a banner that names the extension, with Retry, and keeps the surfaces'
// 'a declared secret of this extension shows above its content; another extension\'s does not'
// 'an approval of this page shows on it and is answered there; one of another page does not'
// 'a page is busy during a tap, and takes the next tap after it'
// 'leaving the page closes it'
// 'content is not cut to the chat\'s height cap'
// 'openUrl asks as elsewhere; openModelPicker is unknown to this catalog'
// 'typed text stays while the list below it is updated'
// 'typed text is replaced when the extension writes that field\'s path'
// 'a page that goes away while open closes itself'

// extensions_page_test.dart
// 'extensions with a page are listed at the top, built-ins included'
// 'an installed extension with a page has a Settings button; one without has none'
// 'with no pages there is no list and no heading'

// ui_slots_test.dart
// 'a data-only change keeps the surface; a component change reloads it'
// 'a key removed from the data is removed from the live data'
```

- [ ] **Step 4: Run them.** `cd ui && flutter test test/settings/extension_settings_page_test.dart test/extensions_page_test.dart test/ui_slots_test.dart`.
  Expected: the new ones fail.
- [ ] **Step 5: Implement.**
  - The page, top to bottom: title, header line, **Manage extension**, the failure banner, secret cards, approval cards,
    then the frame with one `SurfaceView` per key.
  - The header line is `Extension · shipped with PiDroid · 1.2.0` or `Extension · installed · 1.2.0`.
  - The banner is `<name> could not load its settings.` with the error under it; after a cancel by the system,
    `Stopped while PiDroid was in the background.`
  - Each page has its own `SurfaceServices`, with the basic and `pidroid-settings` catalogs. `openUrl` uses the
    existing link confirmation (`_openSurfaceLink` in `shell.dart`).
  - The data change: walk the old and new JSON objects together, and send `updateDataModel` for each path that differs.
    A list that differs is sent whole. A removed key is sent with no value.
- [ ] **Step 6: Run the widget tests again,** then all of `flutter test`. Expected: pass.
- [ ] **Step 7: Measure.** On an emulator, open a page of 128 KiB and update one row. Put the time from the stored change
  to the drawn frame in the PR. The threshold is in "The 128 KiB limit".
- [ ] **Step 8: Commit.** `Show extension settings pages (pid-h045)`. For product acceptance, take screenshots of the
  list, the page with each header, a declared secret, a card, a busy page and a failed page, in light and dark.

---

### Task 3: Declared documents, recorded and cleaned up

**Files:**
- Create: `core/pidroid-core/src/ext/documents.rs`, `runtime-js/src/core/documents.ts`
- Modify (in `core/pidroid-core/src/`): `ext/manifest.rs`, `ext/mod.rs`, `ext/store.rs`, `ext/proposal.rs`,
  `policy/schema.rs`, `policy/mod.rs`, `agent.rs`, `ui/app.rs`, `export.rs`, `export/compose.rs`; and `runtime-js/src/entry.ts`
- Test: `core/pidroid-core/tests/ext_manifest.rs`, `ext_store.rs`, `backup.rs`, `export.rs`, `ext_documents.rs` (new) in
  the same folder; `runtime-js/test/documents.test.mjs` (new)

**Interfaces:**
- Consumes: `liveHandlers()` (Task 1), `liveToolCalls`, `liveRuns`, `turn_off`.
- Produces:

```rust
// ext/documents.rs
pub struct DocumentDecl { pub title: Option<String>, pub schema: Option<serde_json::Value> }
/// `pidroid.documents` of extension `name`; the error starts with the field.
pub(crate) fn documents(name: &str, v: &serde_json::Value) -> Result<BTreeMap<String, DocumentDecl>, String>;
pub(crate) fn owns(ext: &str, kind: &str) -> bool;
// Manifest gains: pub documents: BTreeMap<String, DocumentDecl>

// ExtensionStore
pub fn document_kinds(&self, ext: &str) -> Result<BTreeMap<String, Option<String>>, ExtError>; // kind to title
pub fn extensions_with_documents(&self) -> Result<Vec<String>, ExtError>;
pub(crate) fn queue_document_cleanup(&self, ext: &str) -> Result<(), ExtError>;
pub(crate) fn waiting_document_cleanups(&self) -> Result<Vec<(String, Vec<String>)>, ExtError>;
pub(crate) fn document_cleanup_done(&self, ext: &str) -> Result<(), ExtError>;

// Agent
pub async fn delete_extension(&self, name: &str, version: Option<&str>, with_documents: bool) -> Result<(), AgentError>;
/// Deletes an installed extension's saved settings. Cancels its page call first.
pub async fn delete_extension_documents(&self, name: &str) -> Result<(), AgentError>;
```

```sql
-- policy.db, SINCE_2_6_0
CREATE TABLE ext_documents (ext TEXT NOT NULL, kind TEXT NOT NULL, title TEXT, PRIMARY KEY (ext, kind)) STRICT;
CREATE TABLE document_cleanups (ext TEXT NOT NULL, kind TEXT NOT NULL, PRIMARY KEY (ext, kind)) STRICT;
```

```ts
// core/documents.ts. `false`: something is still running, so nothing was retired. `force` skips that check.
export function retireDocuments(ext: string, kinds: string[], force: boolean): Promise<boolean>;
```

- [ ] **Step 1: Write the failing manifest and store tests:**

```rust
// ext_manifest.rs
// documents_are_read: kind, title and schema are kept; none declared gives an empty map.
// a_kind_must_begin_with_the_name: `other.settings`, `trips` and `trips.` are refused, naming
//   `pidroid.documents.<kind>`; `trips.settings` is accepted. (Names have no dot, so a prefix names one extension.)
// a_schema_must_be_an_object, an_unknown_key_in_a_declaration_is_refused
// pi_and_pidroid_may_not_declare_documents
// ext_store.rs
// pi_and_pidroid_are_refused_for_a_new_extension, and a_new_version_of_an_installed_pi_is_taken
// kinds_of_every_version_are_kept: 1.0 declares a, 2.0 declares b, 1.0 is deleted: both kinds are recorded.
// a_title_follows_the_newest_install
// backup.rs
// release_2_6_0_opens: the 2.6.0 fixture opens at 24 with both tables empty and its data unchanged.
```

- [ ] **Step 2: Run them; implement; run again.** `ExtensionStore::place` writes `ext_documents` in the transaction that
  inserts the version. In `schema.rs` add `RELEASE_2_6_0: i64 = 23`, the batch `SINCE_2_6_0`, `VERSION = 24`, and
  their places in `statements`, `open_schema` and the refusal text. Do not change the frozen batches or capture a
  fixture again. The name check for `pi` and `pidroid` is its own function, called from `begin` and `edit`, not part
  of `is_reserved_name`.
- [ ] **Step 3: Write the failing cleanup tests:**

```rust
// ext_documents.rs
// deleting_keeps_documents_unless_asked: false leaves the document and its recorded kind; true removes both.
// deleting_one_version_never_deletes_documents
// turning_off_and_updating_keep_documents
// every_versions_kinds_are_cleaned
// a_kind_outside_the_prefix_is_never_retired: a row `trips` / `pidroid.conversations` put straight in the table is
//   skipped and logged; the conversation list is intact.
// a_live_tool_call_puts_the_cleanup_off: the document stays until the next start, then is gone before any extension
//   loads.
// a_suspended_or_failed_runtime_keeps_the_request
// installing_the_same_name_first_cleans_up: delete with documents while a call is live, install the same name, save:
//   the new extension reads its initial value, and its save is still there after a restart.
// a_page_handler_cannot_bring_a_document_back: a handler that ignores its signal and commits after the delete fails.
// deleting_an_installed_extensions_settings_works_after_a_rollback: a version 3 document, code at version 2; after
//   the delete the page opens.
// export.rs
// document_kinds_follow_extensions, a_restore_drops_waiting_cleanups
```

```js
// documents.test.mjs
// "retires a stored version 3 document without knowing its version"
// "a kind that was never saved is not an error"
// "one commit retires all the kinds"
// "returns false and retires nothing while a tool call, a run or a page handler is live"
```

- [ ] **Step 4: Run them.** `-E 'test(ext_documents) | test(export)'` and `npm test`. Expected: fail.
- [ ] **Step 5: Implement.** The existing caller in `ui/app.rs` passes `false` until Task 4. `delete_extension` queues the cleanup in Rust first, then turns the extension off, deletes
  it and tries the retire. The order at a start: end leftovers, run waiting cleanups with `force`, load extensions.
  Activating an extension with a waiting cleanup runs it first, with `force`. A cleanup that is done removes the
  extension's `document_cleanups` rows, and its `ext_documents` rows if no version of it is installed. In JS,
  `retireDocuments` makes a session definition for each kind with `defineDoc` and calls `tx.retireDoc` in one
  `harness.commit`. Upstream finds the record by kind and scope and does not check the version (`#findRetirement` in
  `dist/session/transaction.js`). In a restore, `ext_documents` goes with the Extensions part, and `document_cleanups`
  is emptied.
- [ ] **Step 6: Run them again,** with `ext_store`, `backup`, `agent_lifecycle` and the feature-gated pinned tests.
  Expected: pass.
- [ ] **Step 7: Commit.** `Record and clean up extensions' documents (pid-h045)`.

---

### Task 4: Saved settings in the app

**Files:**
- Modify (Rust, in `core/pidroid-core/src/`): `ui/app.rs`, `ui/api/mod.rs`, `ui/api/types.rs`, `ui/review.rs`,
  `ext/proposal.rs`, `export.rs`, `export/compose.rs`; the generated bridge
- Modify (app): `ui/lib/gateway/gateway.dart`, `ui/lib/gateway/rust_gateway.dart`,
  `ui/lib/settings/extensions_page.dart`, `ui/lib/settings/extension_settings_page.dart`,
  `ui/android/app/src/main/java/app/pidroid/restore/RestoreActivity.kt`
- Test: `core/pidroid-core/tests/ext_propose.rs`, `core/pidroid-core/tests/export.rs`, `ui/test/extensions_page_test.dart`,
  `ui/test/settings/extension_settings_page_test.dart`, `ui/test/review_card_test.dart`, and the Kotlin unit test that
  covers `partLines`

**Interfaces:**
- Consumes: Task 3's store and agent functions; `UiSettingsRun.saved_by_newer`.
- Produces: `UiExtension.documents: bool` (it has recorded kinds); `delete_extension(name, version, with_documents)`;
  `delete_extension_documents(name)`; `ProposalCard.documents: Vec<DocumentCardEntry>` with
  `DocumentCardEntry { title: String, change: Change }` (`#[serde(default)]`, so stored cards still open);
  `BackupContents.savedSettings: List<String>` (extension names).

- [ ] **Step 1: Write the failing tests:**

```rust
// ext_propose.rs
// an_update_says_which_saved_settings_it_adds_or_drops: added and removed kinds give an entry; an unchanged kind, or
//   one whose schema or title alone changed, gives none.
// a_first_install_lists_what_it_will_save
// a_title_is_cleaned_like_other_card_text; without a title the kind is shown.
// export.rs: the_summary_names_extensions_with_saved_settings, only when the backup holds conversations.
```

```dart
// 'deleting an extension with documents offers "Also delete its saved settings", unticked'
// 'unticked, the dialog says that a later extension of the same name can read them'
// 'deleting one version, or an extension without documents, offers nothing'
// 'the tick is passed on'
// 'a page whose settings were saved by a newer version offers Delete its saved settings beside Retry'
// 'that button asks first, deletes, then opens the page again'
// 'another failure offers only Retry'
```

  Kotlin: `the conversations line names the extensions whose saved settings it holds`.

- [ ] **Step 2: Run them.** Expected: fail.
- [ ] **Step 3: Implement,** with this copy:
  - Delete dialog tick: **Also delete its saved settings**. Unticked, under it: `Kept settings can be read by a later
    extension named <name>.`
  - Update card, section "Saved settings": `Adds: <title>` or `No longer uses: <title>`. The second does not say that
    anything is deleted, because an update deletes nothing.
  - Banner: `These settings were saved by a newer version of <name>.`, with **Retry** and
    **Delete its saved settings**. Its confirmation: `Delete the saved settings of <name>? This can't be undone.`
  - Restore screen, Conversations line: `included, 3 attachments, saved settings of trips and notes`.
- [ ] **Step 4: Run them again,** with the affected Flutter files and the Android unit tests. Expected: pass.
- [ ] **Step 5: Commit.** `Let the user delete an extension's saved settings (pid-h045)`. Take screenshots of the dialog
  (ticked and unticked), the update card, the banner and the restore line.

---

### Task 5: Example, guide and acceptance

**Files:**
- Create: `runtime-js/agent-docs/examples/extensions/settings-page/package.json`, `index.ts`, `test.ts`
- Modify: `runtime-js/agent-docs/docs/extension-ui.md`, `runtime-js/agent-docs/docs/extensions.md`, the `pidroid:ui` test
  mock used by extension tests, `ui/integration_test/app_test.dart`, `ui/integration_test/shards.txt`
- Test: `runtime-js/test/agent-docs.test.mjs`, `core/pidroid-core/tests/ext_tests.rs`

**Interfaces:**
- Consumes: everything above.
- Produces: an example named `settings-page`, which declares the document `settings-page.settings`.

- [ ] **Step 1: Write the failing tests:** `the settings guide names its example, the catalog, the 128 KiB limit and the
  documents key` in `agent-docs.test.mjs`, and in `ext_tests.rs` a test that the shipped `settings-page` example passes
  its own tests, as `plan-notes` has.
- [ ] **Step 2: Write the example.** One page with a switch (saved in its document), a text field, a list drawn with a
  template, a **Check** button that fetches an address and so raises a card, and an `openUrl` link. Its tests open the
  page, tap the switch and read the document back. The sandbox mock needs a way to run `onOpen` and `onAction` with a
  fake page context.
- [ ] **Step 3: Write the guide.** In `extension-ui.md`: a "Settings pages" section, the slot in the table, what a page
  may not do (secrets, permissions, dialogs), that leaving stops the handler, that a field bound to a path keeps its
  text unless the extension writes the path, and to use a template for a long list. In `extensions.md`: the
  `documents` key, `version` and `migrate`, that families and undeclared documents are not cleaned up, and that
  nothing secret belongs in one.
- [ ] **Step 4: Run the tests.** Expected: pass.
- [ ] **Step 5: Emulator acceptance** (one journey in `app_test.dart`, on run.cloud, with the example installed):
  1. Settings → Extensions lists the page; its header says "installed".
  2. **Check** shows the normal card on the page and in the Inbox; Allow finishes it.
  3. Leaving during a card withdraws it.
  4. A version whose `onOpen` throws shows the banner, and other Settings pages still open.
  5. The page offers no way to grant permissions, turn off or remove the extension, or answer a review, except through
     the app's own header and cards.
  6. Delete it with the tick, install it again: the switch is back to its default. Without the tick it is kept.
  Check by hand that no emulator is left running.
- [ ] **Step 6: Commit.** `Document extension settings pages (pid-h045)`. Add a note to pid-a55s that a built-in's
  `documents` still have to reach Rust, and one to pid-1m5w that `openReview` joins the `pidroid-settings` catalog
  there.

---

## Order and pull requests

Tasks 1 and 2 are one feature, but each can be reviewed and merged alone: after Task 1 nothing shows. Task 3 needs only
`liveHandlers` from Task 1, so it can run beside Task 2. Task 4 needs Tasks 2 and 3. Task 5 is last.

The PRs for Tasks 1 to 4 have a "New surface" heading, and the software architect answers yes or no before each merge.
The architect wrote the design, so a fresh reviewer checks this plan against `docs/architecture.md` before Task 1 starts.
Then the new surface is listed for the owner in the project chat, without waiting for an answer.
