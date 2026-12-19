# PiDroid v2 Phase 8: extension surfaces, UI slots and commands

Status: implemented on branch `claude/happy-fermi-ksbejv`, 2026-12-19 (designed 2026-12-17, approved by the owner). Epic pid-3q46, design ticket pid-dk3l. Phase 8b (renderers for custom entries, messages and
tools) is a separate epic and design.

## 1. Intent

Extensions can draw their own interactive A2UI surfaces in named places in the app, have taps on those surfaces run
the extension's own code instead of a model turn, and register commands the user runs from the chat. The agent, or
the user, can then change the app's chrome on the phone by writing or editing an extension, with no new APK, as Phase
7 made possible for PiDroid's own JS.

The first slot is the conversation's status line. It ships as a built-in extension, and a third-party extension can
add to it or replace it.

Inspiration is pi-coding-agent's extension UI (1.10.0, `docs/extensions.md`: widgets, status and footer; custom
components; commands; the `plan-mode`, `questionnaire`, `status-line` and `widget-placement` examples). Pi's UI API
is a terminal API: in its RPC mode only dialogs, `setStatus`, string `setWidget` and `setTitle` reach a remote client
(`docs/rpc-extension-ui.md` L8-25), and Pi Durable has no `ctx.ui` at all. So this is PiDroid's own layer, shaped
after Pi's concepts, not its signatures (owner, 2026-12-03: "Inspiration, not a contract").

## 2. Goals, non-goals, anti-goals

Goals:

- An `onAction` path: a tap on an extension-owned surface runs that extension's handler, without a model turn, and
  works when the runtime was suspended at the time of the tap.
- Slots: the **status line** and **widgets above and below the composer**.
- **Custom input**: an extension's surface temporarily replaces the composer and returns the user's answer to the
  extension; `select`, `confirm` and `input` dialogs built on it.
- **Commands**: an extension registers commands; they appear in the composer's `/` sheet beside prompts and skills;
  a command's handler can show slots and custom input, send messages and start turns.
- The built-in status line moves from Flutter code (`ChatStatsLine`) into a built-in extension, with the same look and
  the same tap to the native model picker.
- Rust attributes extension calls from its own record of the call where one exists (pid-z0h7, "Attribute extension
  calls from the gate record, not a caller-claimed ext id"), since slot ownership depends on it.
- Agent-facing docs, so the agent writing an extension knows how to use commands, slots, custom input and taps.

Non-goals (owner, 2026-12-17):

- Header and working-indicator slots: later.
- Renderers for custom entries, custom messages and tools: Phase 8b.
- The A2UI library upgrade (pid-nopw, "Upgrade A2UI libraries"): its own ticket. Phase 8 stays on `a2ui_core` 0.10.0,
  `a2ui_flutter` 0.6.0, `@a2ui/agent` 0.3.0.
- A Settings screen to choose which extension fills a slot. Precedence is automatic, as in Pi.
- Keeping the runtime always awake and moving conversation data into Pi Durable documents (pid-4w3g, owner idea to
  decide later).
- The unplaced A2UI feature tickets stay unplaced: pid-8z7s (the agent calls phone-side functions), pid-s9q7 (forms
  that send their whole data model), pid-2l6x (async catalog functions), pid-lsyg (extension macros). None is needed:
  custom-input forms return field values through action `context` bindings, as chat forms do today.
- Phase 7 follow-ups pid-gykd (deferred reconcile: cap retries and tell the user) and pid-vx3n (bound
  `describeDerived()` output) are not part of this design; they stay ready on their own and can be done in parallel.
- Command argument autocompletion (Pi's `getArgumentCompletions`): later, ticketed.

Anti-goals (would make the phase a failure even if it works):

- A slot surface that can be mistaken for an approval card or other trusted UI. Extension surfaces are always drawn
  inside `AgentContentFrame` (ui/lib/agent_frame.dart), like every agent-made surface.
- The status line costing a JS call per streamed token, or freezing while the runtime is suspended.
- An open dialog or command that pins the runtime awake or is lost when Android kills the process.
- A second, parallel A2UI pipeline. Slot surfaces use the same catalog, the same Rust shape checks (`validate_components`,
  core/pidroid-core/src/a2ui.rs) and the same Flutter `SurfaceView` as chat surfaces.

## 3. Constraints

- Upstream first (CLAUDE.md). Durable primitives used here: tasks with phases, signals and sleeping
  (pi-durable 1.8.0 README, "Sleeping and Waking Up", "Signals"); A2UI v1.0 `functionCall` actions to catalog
  functions with `requiresUserActivation` (a2ui_core 0.10.0; PiDroid's `openUrl` already works this way,
  ui/lib/catalog.dart). Recheck the README sections on 1.10.0 when building; nothing in 1.9 or 1.10 touches them.
- Offline self-modification (owner decision 34): everything here works with no network.
- Pre-release data policy: the slot store is a new schema. Bump the version of whatever file holds it and refuse older
  data with a "delete the data dir" error; no migrations.
- Trust model (architecture spec §7, "What is given up"): extensions trust each other and Rust enforces nothing per
  extension. Slot ownership is integrity, not security. Attribution from Rust's records is as good as the record:
  where the record comes from JS, it is advisory, until extension isolation (spec §12).
- Each runtime call runs within the 2 s CPU slice (`RuntimeLimits.cpu_slice`).
- Naming: `FeedSlot` in runtime-js/src/ui-feed.ts already means a running tool call. Use `UiSlot`/`slot` with the
  qualifier "UI slot" in code and docs, and rename nothing existing.

## 4. Approaches

Where slot contents live and how a tap reaches an extension while the runtime may be asleep:

1. **Rust keeps slot contents; taps become signals to Pi Durable tasks** (chosen). Rust stores each UI slot surface
   per slot, key and scope, as it stores Home pins, so slots show while the runtime is suspended. A command, a dialog
   or custom input runs as a Durable task that sleeps on a signal; a tap delivers the signal, and the runtime can be
   closed while the user decides. `onAction` runs as a short Durable task. The status line binds to data the app fills
   in, so its numbers move with no JS running.
2. **Slot contents in a Durable document, pushed through the conversation feed.** Closest to upstream's "everything a
   UI needs is committed state", but the app only sees it while the runtime is awake unless Rust caches it, which is
   approach 1 plus a layer.
3. **Live callbacks in the runtime (v1's `SlotRuntime`).** Simplest; an open dialog keeps the runtime awake and a crash
   loses it.

The owner chose 1 (2026-12-17), and noted that 2 with an always-awake runtime may be the better long-term strategy
(pid-4w3g).

## 5. Design

### 5.1 The extension API

A new per-extension module, `pidroid:ui` (beside `pidroid:surface`, bound per extension by `bind(ext)` as the others
are, runtime-js/src/pidroid/). Sketch, not final signatures:

```ts
import { ui } from "pidroid:ui";

// UI slots
ui.setSlot(slot: "status" | "statusLine" | "aboveComposer" | "belowComposer", key: string,
           surface: SlotSurface | undefined, opts?: { conversationId?: string; order?: number }, context?)
ui.updateSlot(slot, key, path: string, value: unknown, opts?, context?)   // data-model update, A2UI semantics

// Commands and taps, registered through the extension's own pidroid:ui instance (as Pi's pi.registerCommand)
ui.registerCommand(name, { description, handler: async (args: string, ctx) => { ... } })
ui.onAction(async (action, ctx) => { ... })   // taps on this extension's slot surfaces

// Inside a command handler or onAction: ctx.ui
await ctx.ui.custom(surface, opts?)      // replaces the composer; resolves with the action, or undefined on cancel
await ctx.ui.select(title, options)      // built on custom()
await ctx.ui.confirm(title, message)
await ctx.ui.input(title, placeholder?)
ctx.ui.notify(message, level?)           // a transient snackbar
await ctx.sendUserMessage(text, { deliverAs?: "steer" | "followUp"; triggerTurn?: boolean })
```

Commands and `onAction` are registered through `pidroid:ui`, not as new fields on Pi Durable's `defineExtension`:
`installExtension` (runtime-js/src/extensions.ts) rebuilds an extension from Durable's known fields only, and
`isExtension` requires tools, hooks or sections. The registry is per extension and version and is rebuilt at every boot
as the extension modules load, so `pidroid.ext-run` looks the handler up by `(ext, name)` when it runs. An extension
that only registers commands needs no tools; the loader accepts it (builder's call how: a marker field, or an empty
`tools` list). (Builder check; my call.)

`SlotSurface` is `{ components, data? }`: a flat A2UI v1.0 component list with one `root`, using the runtime's catalogs,
the same form `pidroid.toolViews` components take. Extensions write it as JSON, or compile Express with the a2ui
built-in's helper if the builder finds that cheap to expose. The builder decides between JSON-only and both.

### 5.2 UI slots

| Slot | Kind | Holds | Size limit |
|------|------|-------|------------|
| `status` | stacking | one segment per extension key, in one row | one line high; each segment cut to fit |
| `statusLine` | last-wins | replaces the whole status line | one line high |
| `aboveComposer` | stacking | widgets, one per key | 160 dp each; the stack scrolls past 40% of the screen |
| `belowComposer` | stacking | same | same |

- **Stacking** slots show every key's surface, ordered by `order` (default 0), then by extension load order, then by key.
  This is Pi's keyed `setStatus` and `setWidget`.
- **Last-wins** slots show the surface of the extension that set it last; clearing it (`undefined`) shows the previous
  holder's surface again if it still has one, else the built-in. This is Pi's `setFooter`. The store keeps every holder
  with a set time, so clearing needs no extension to re-send anything.
- **Scope:** `conversationId` absent means the surface applies to every conversation; present means only that one. A
  conversation-scoped entry overrides a global one with the same slot, extension and key.
- **Ownership:** a slot entry is keyed by `(slot, extension, key, scope)`. An extension changes only its own entries
  (with the trust-model caveat in §5.7).
- **Limits** (the builder may tune them): 8 keys per extension per slot; components plus data at most 32 KiB per entry,
  checked by Rust with `validate_components`; Rust accepts every update but pushes slot changes to
  the app at most 4 times a second (the newest state wins), so a fast-updating extension costs no extra UI work.
- **Lifecycle:** Rust deletes an extension's entries when it is disabled or uninstalled, and at boot drops entries of
  extensions that are not loaded. Entries survive runtime restarts and suspension.

### 5.3 App-filled data

Every UI slot surface's data model has a read-only branch the app fills, `/app`, so a surface can bind to live
conversation data without JS:

- `/app/conversation`: `provider`, `providerLabel`, `model`, `modelName`, `thinkingLevel`, `contextTokens`,
  `contextWindow`, `folder`, `busy`, plus display-ready text so surfaces need no formatting functions:
  `folderName` (the last path segment, empty for `/workspace`, as `ChatStatsLine` shows it today), `contextText`
  (`formatTokens` output such as `12k / 200k`, as the line shows it today, with `–` for unknown counts). Sourced from the feed's `FeedAgent` and `FeedLive` (runtime-js/src/ui-feed.ts), which
  Rust already holds for the open conversation.

Flutter writes `/app` into each slot surface's processor when the values change; writes from an extension to `/app`
are refused by Rust. Token updates therefore cost no JS call and keep working while the runtime is suspended (the last
held values stay).

### 5.4 The built-in status line

A built-in extension, `status-line`, sets one `status` segment with key `model`, global scope, bound to
`/app/conversation`. It reproduces `ChatStatsLine` (ui/lib/conversation/model_picker.dart): provider badge, then
`<folder> · <model> · thinking <level> · <used>/<window>`. A tap calls the catalog function `openModelPicker` (§5.5),
so the picker stays native.

`ChatStatsLine` is removed, with no Flutter fallback (owner, 2026-12-18). With no status surface held (before the
runtime first reports, or when no extension fills the slot) the status row is empty and takes no height. The
"Choose model" chip for a conversation with no model moves into the extension too: `/app/conversation` carries a
display-ready `modelLabel` ("Choose model" when no model is set), and the same tap opens the picker.

The match is close, not pixel-exact: the whole line now sits inside `AgentContentFrame` (an anti-goal in §2 forbids
extension UI outside it), and the badge is drawn with basic-catalog components. No golden test; a widget test checks
the text and the tap. (Builder check; my call.)

A third-party extension can add a segment beside it (`status`), or replace the whole line (`statusLine`).

### 5.5 Catalog functions for app actions

A PiDroid catalog (in Flutter's `pidroidCatalog()` and the runtime catalog notes) adds renderer-only functions with
`requiresUserActivation`, called from an action's `functionCall`, the way `openUrl` works:

- `openModelPicker()`: opens the native model picker for the current conversation.

They run in Flutter without reaching JS or Rust. Flutter implements them by subclassing a2ui_core's
`FunctionImplementation` with `requiresUserActivation: true` (a2ui_core `lib/src/core/catalog.dart`; checked on 0.11.0,
confirm on the pinned 0.10.0). They live in their own small catalog, `pidroid-app`, which only slot and custom-input
surfaces get: Rust refuses that catalog id on chat surfaces, and the runtime's catalogs for `render_ui` omit it, so a
model-drawn button cannot open app screens. The list is meant to grow (open Settings, open the
working folder) as extensions need them, one reviewed function at a time.

### 5.6 Taps, commands and custom input as Durable tasks

**Routing.** A tap on a slot surface or custom-input surface goes from Flutter through `submit_ui_message`
(core/pidroid-core/src/ui/app.rs) with the same checks as chat taps (`check_ui_message`). Rust looks up the surface's
owner in its own store, not in the message, and routes:

- chat surface: a model turn, unchanged;
- slot surface: the owner's `onAction`;
- custom-input surface: a signal to the task that is waiting on it.

If the runtime is suspended, Rust reopens it first, as `submit_ui_message` does today.

**One runner task.** A Durable task kind of PiDroid's, `pidroid.ext-run`, runs one extension handler: a command
(`{ext, command, args, conversationId}`) or an action (`{ext, slot, key, action, conversationId}`). Its phase calls the
handler with a `ctx`. Calls to `ctx.ui.custom()` and the dialogs are numbered in call order. The nth call:

- if signal key `ui-n` already holds a value, returns it at once;
- otherwise shows the surface (Rust stores it as the conversation's custom input, owned by this task) and ends the
  phase asleep on `ui-n`, with the handler's `args` in the checkpoint.

When the signal arrives the phase reruns the handler from the top; earlier dialog calls return their stored answers,
and the handler reaches the next unanswered one. This keeps authoring straight-line (`const a = await ctx.ui.select(...)`)
while surviving suspension and process death. The rule for extension authors, the same as Durable's for phases and
tools that park: code before a dialog runs again on every wake, so keep its side effects idempotent, or do them after
the last dialog.

- `ctx.sendUserMessage` before a dialog is idempotent on its own: the runtime gives it a `requestId` derived from the
  run's task id and the call's index, and Durable's inbox drops the repeat. (Builder check; my call.)
- Each run records the extension and version it started on. Disabling, uninstalling or reinstalling the extension
  aborts its runs and clears any custom input they show, so a rerun never replays answers into code that changed. The
  Stop button and a conversation abort cancel that conversation's runs the same way. (Builder check; my call.)
- The task kind is PiDroid's built-in one, so a run never becomes a Durable task with a missing definition; a missing
  handler (an extension that failed to load) ends the run with an error snackbar.
- Cancel (Android back or a cancel button) resolves the dialog with `undefined`.
- At most one custom input per conversation. A second request while one is showing queues behind it.
- A handler that throws ends the task; its error shows as a snackbar naming the extension.
- `onAction` handlers usually finish in one phase. A handler's CPU is the runtime's 2 s slice per run.

**Approvals in runs** (owner, 2026-12-17: option 1 of three). A run's gated requests (a fetch, a file write, `ext_propose`)
go through the same broker checks as a tool call, with the run's lease. Its approval cards attach to a row in the chat
for the run, as they attach to a tool call's row:

- A command always gets a row, "Ran /<name> · <extension>", anchored by a transcript entry the model does not see
  (Durable `submit({type: "write", entry: {kind: "pidroid.ext-run", data}})`, pi-durable README "Custom entries"), and
  shaped by the feed (`MESSAGE_KINDS`, runtime-js/src/ui-feed.ts) like a tool row: status, and its approval cards
  attached by task id.
- An `onAction` run gets a row only when it first needs a card, so ordinary taps on a status segment or widget don't
  fill the chat. (My call.)
- The alternatives were cards in the Inbox only, or refusing gated requests in runs.

**Commands in the `/` sheet.** The runtime reports registered commands (name, description, extension) to Rust with the
rest of the boot report, and the composer's `/` sheet (ui/lib/composer.dart) lists them in a **Commands** section
before prompts and skills. Choosing one with text after it runs it with that text as `args`. Name clashes get Pi's
suffixes in load order (`review:1`, `review:2`). Composer slots and custom input belong to their conversation: they show above, below or in place of the
composer only while that conversation is the open tab. On Home and Settings no slots show. A dialog opened for a
conversation that isn't open waits; the conversation's row in the drawer shows a new waiting badge until it is answered
(the drawer has no per-conversation badge today; `UiConversationMeta` gains a `waiting` flag). (Builder check; my call.)

Commands run whether or not the agent is busy; `sendUserMessage`
follows Durable's inbox (`whenBusy` "steer" or "followUp").

### 5.7 Attribution (pid-z0h7)

Rust records who owns what at the points where it is the one deciding:

- A slot set or update made inside a tool call is attributed from the call's lease: `Broker::lease_tool(token)`
  (core/pidroid-core/src/broker/approvals.rs) gives the tool, and Rust's tool-to-extension table gives the extension.
  The loader reports each extension's tools to Rust when it installs that extension (`installExtension`,
  runtime-js/src/extensions.ts, which already checks tool names are unique), including extensions the runtime creates
  while it runs (the `mcp-http` built-in's). Rust keys the table by extension and version: a reinstall replaces that
  extension's row, an uninstall or disable releases it, and a report that claims a tool another loaded extension owns
  is refused. The loader is JS, so against hostile extension code this is still advisory (§3),
  but no single call chooses its own attribution any more.
- Inside a `pidroid.ext-run` task, the extension is Rust's own record. When Rust routes a tap or command it records a
  pending route (extension, command or action, conversation) and passes its token to JS; when the runner task starts,
  JS reports the task id with the token, and Rust mints the run's lease bound to that task and to a pseudo-tool name
  `run:<ext>/<command>` (or `run:<ext>/action`). From then on the run passes the gate like a tool call (§5.6,
  "Approvals in runs").
- Outside both (a hook, a background task), the extension name comes from the module instance, as today. This is
  advisory and documented as such (§3).
- The same lookup replaces the caller-claimed id where a lease exists: `ext_propose` and `ext_edit`
  (core/pidroid-core/src/ext/proposal.rs, `PROPOSER` check) and `surface_apply`'s `ext == "a2ui"` check
  (core/pidroid-core/src/agent.rs). `source_propose` already checks its lease's tool (`tool_call_only`,
  core/pidroid-core/src/jsbuild/proposal.rs) and is the model. The ticket also names `open_pull_request` and
  `js_overlay_export`; no host functions by those names exist in the tree (checked 2026-12-18), so they need nothing.
  This closes pid-z0h7.
- Rust learns each extension's tools from the value the generated install module already returns (`{tools,
  providers}` from `installExtension`), which `load_version` and `hot_load` (core/pidroid-core/src/agent.rs) discard
  today, and from a new report when the runtime creates an extension itself (`installRuntimeExtension`).

### 5.8 Flutter

- `ConversationPage` (ui/lib/conversation/conversation_page.dart): the status line row becomes a `UiSlotRow` showing
  the `statusLine` holder, else the `status` segments side by side, else nothing.
- The shell's body column (ui/lib/shell.dart) gets `aboveComposer` and `belowComposer` stacks around the `Composer`, and
  shows the custom-input surface in the composer's place while one is open.
- Each slot surface is a `SurfaceView` (ui/lib/home/surface_view.dart) in an `AgentContentFrame`, with strict
  validation as pinned surfaces use.
- A new FFI watch (`watch_ui_slots(conversationId)`) streams the current slot entries and custom input for the open
  conversation.

### 5.9 Agent docs

The UI material goes in a new file, `runtime-js/agent-docs/docs/extension-ui.md`, so extensions that need no UI don't
read it, and `extensions.md` stays the core guide (owner, 2026-12-18):

- `extension-ui.md` covers commands, UI slots (which exist, stacking vs last-wins, scope, limits, `/app` data), custom
  input and dialogs (the rerun rule in §5.6, with an example), `onAction`, approvals in runs, the `pidroid-app` catalog
  functions, and the existing UI material that moves out of `extensions.md`'s "Custom UI" section (tool views,
  generated UI, pinned surfaces).
- `extensions.md` keeps a short "Custom UI" section: one paragraph on what is possible and a link to `extension-ui.md`.
- The pointers are updated to name the new file: the docs built-in's "When asked about" line
  (runtime-js/src/builtins/docs/index.ts L15), the agent-docs README's opening paragraph, and the a2ui skill
  (`/resources/skills/a2ui/SKILL.md`), which gets a short note pointing extension authors to it. Check
  core/pidroid-core/tests/resources.rs for a list of shipped doc files that needs the new one.
- A worked example extension ships beside the existing examples (`examples/extensions/`): a small `plan-mode`-style
  extension with a command, a status segment, a widget and a dialog.

## 6. Testing

- Rust: slot store (stacking order, last-wins fallback, scope override, limits, coalescing, cleanup on disable and at
  boot); routing of taps by owner; attribution from leases; `/app` writes refused.
- JS: `pidroid.ext-run` rerun semantics (answers replayed, idempotent prefix, cancel, throw), command registration and
  clashes, the status-line extension's surface.
- Flutter: slot rows and stacks, custom input replacing the composer, `/app` binding updates, `openModelPicker`, the
  `/` sheet's Commands section.
- Emulator journey: install an extension that registers a command, run it from `/`, answer a `select` dialog after the
  app was killed and reopened, see its status segment and widget, tap the widget and see `onAction`'s effect.

## 7. Decisions made in this design, for the owner

| # | Question | Decision |
|---|----------|----------|
| D1 | Which slots ship? | Status line (stacking segments plus a last-wins whole-line replacement) and widgets above and below the composer. Header and working indicator later (owner). |
| D2 | Several extensions in one slot? | Fixed per slot: stacking or last-wins, as in Pi; no Settings screen (owner). |
| D3 | Reserved action for the model picker? | A renderer-only catalog function, `openModelPicker` (owner's suggestion). Offered to slot surfaces only. |
| D4 | Where do slot contents live? | Rust, as with Home pins (owner chose approach 1). |
| D5 | Authoring model for dialogs that survive suspension | Straight-line async handlers rerun from the top with answers replayed, rather than explicit phase machines. |
| D6 | Status line updates per token | Bindings to app-filled `/app/conversation` data; no JS per token. |
| D7 | Fallback when no status surface | None: `ChatStatsLine` is removed and an empty slot takes no height (owner). |
| D8 | pid-z0h7 | Folded in; attribution from leases where Rust has one, advisory elsewhere. |
| D9 | Unplaced A2UI tickets (pid-8z7s, pid-s9q7, pid-2l6x, pid-lsyg) | Stay unplaced; not needed here. |
| D10 | pid-gykd, pid-vx3n | Not in this phase; independent. |
| D11 | Command argument autocompletion | Later, ticketed. |
| D12 | Split | Renderers move to Phase 8b (owner). |
| D13 | Approvals for gated requests in commands and taps | A chat row per command run that holds its cards; `onAction` runs get a row only when they need a card (owner chose the row; the lazy row is my call). |
| D14 | Where commands and `onAction` are declared | Registered through `pidroid:ui`, not as new `defineExtension` fields. |
| D15 | A run whose extension changes | Aborted on disable, uninstall or reinstall; Stop and conversation abort cancel runs too. |
| D16 | Tool-to-extension table | Keyed by extension and version; replaced on reinstall, released on uninstall or disable; runtime-created extensions report too. |
| D17 | Status line look | A close match inside `AgentContentFrame`, fed display-ready text from `/app`; no golden test. |
| D18 | App-action functions | A separate `pidroid-app` catalog, given to slot and custom-input surfaces only. |
| D19 | Slots outside the conversation tab | Shown only on their conversation's tab; a dialog for another conversation waits, with a new waiting badge on its drawer row. |
| D20 | `sendUserMessage` replays | Deduplicated automatically by a `requestId` from the run and call index. |
| D21 | Agent docs layout | UI material in a new `extension-ui.md`; `extensions.md` links to it (owner). |

## 8. Left to the builder

- Final names and signatures in `pidroid:ui`, within §5.1's shape.
- Whether `SlotSurface` also accepts Express.
- Where the slot store lives (a table in `surfaces.db` with a version bump, or its own file).
- Exact limits in §5.2.
- How Rust reopens the runtime for a tap and hands it to `pidroid.ext-run` (a new host-to-JS entry, beside
  `submitUiMessage`).
