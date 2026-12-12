# PiDroid v2 UX Batch (Model Picker, Drawer, Web Approvals, Feed Bugs) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the owner's pre-Phase-2 UX batch: a per-conversation model and thinking-level picker with a stats line, a navigation drawer instead of the bottom bar, one web approval per page or site, and fixes for feed scrolling, checklist toggles and the date picker's year list.

**Architecture:**

- **Model picker.** It uses upstream's per-conversation agent. `Conversation.configure({model, thinkingLevel})` is stored in `pi.agent`, and "a change applies from the next request". The models and their thinking levels come from pi-ai (`models.getModels("anthropic")`, `getSupportedThinkingLevels`, `clampThinkingLevel`). The UI asks Rust, Rust validates the input and calls the runtime, and the runtime calls Durable. The stats line is pushed with the feed:
  - the model and level come from the view's `pi.agent` document;
  - "context used" is the newest assistant entry's `usage.totalTokens` (the base of upstream's `estimateContext`, which upstream does not export);
  - "available" is the model's `contextWindow`.
- **Drawer.** The bottom `NavigationBar` goes. A `Scaffold.drawer` with a Material 3 `NavigationDrawer` holds Home, Inbox, Chat and Settings, then **New conversation**, the search field and the conversation rows. The AppBar's `DrawerButton` (badged with the pending approvals) opens it. The shell stays one pane, and the drawer is a widget of its own, so a later multi-window or two-pane layout can reuse it.
- **Web approvals.** A card for a web page (`net` with a URL) offers **Allow this page** (today's exact grant) or **Allow this site**. "Allow this site" is a new trusted answer, `ApprovalAnswer::AllowSite(scope)`, which mints `net:<origin>` with `Target::Any`. That grant covers every page of the origin and, through `Broker::covered_by`, its same-origin redirect hops. The broker still decides everything, and only the trusted card sends the answer. `request_grant` gets a tool view instead of the raw-JSON fallback row.
- **Bugs:**
  - 4a: text rows drop the agent-box height cap;
  - 4b: the feed keeps row state across inserts (`findItemIndexCallback`), and the a2ui guidance says to bind input values;
  - 4c: the PiDroid catalog gives `DateTimeInput` a bounded default range.

**Tech Stack:**

- Flutter 3.50.1, the latest stable (2026-11-20, checked today on `releases_linux.json`);
- `a2ui_flutter` 0.5.0 and `a2ui_core` 0.9.0, the latest on pub.dev (2026-11-23);
- runtime-js on Pi Durable and pi-ai 1.6.1 (pinned). 1.7.0 is the latest, and this batch's APIs are unchanged there (cross-check below);
- Rust 1.97.0 and frb 2.13.0;
- **no new dependencies**.

**Spec:**

- [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md): §7.3 (Approvals steps 1–7, Approval UI, Network egress), §7.5 (one provider, OD-30) and §7.6 (composer "a visible model picker", conversation rendering, "Inline surface state is ephemeral");
- [capability exploration](../specs/2026-11-25-capability-permissions-exploration.md) §4 (leases, redirect hops "covered by B3's rules").

**Inputs:**

- Owner decisions 2026-12-01 (binding, given with this plan's request). They **supersede ruling 1d-R7** ("no model picker") and **narrow ruling 1a-B3**: an exact (page) grant still never covers a redirect, and a site grant does.
- `CLAUDE.md`: check upstream first, the dependency policy, no migration code.

## Upstream cross-check (2026-12-01)

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Pi Durable per-conversation agent | 1.6.1 and 1.7.0 README "Per-Conversation Agent" L481–505; `dist/harness/types.d.ts` L482–550 (`AgentState`, `AgentChange`), L856 (`configure`) | `conversation.configure({ model, thinkingLevel }, ctx)` is one commit, and a change "applies from the next request". `createConversation()` takes the same change as `agent`. An unset level resolves to `"off"` (`dist/harness/agent.js` L259). The two versions are identical here (diffed). | Task 5 |
| Durable view docs | `dist/harness/view.d.ts` L6–17; README L98 | `ConversationView.docs` holds the built-in documents by kind, `pi.agent` among them, so the feed's watch sees a `configure`. | Task 6 |
| Durable context size | `dist/harness/compaction.d.ts` L55–60 (`estimateContext`: "the usage of the newest assistant appended after the head marker …"); `dist/index.d.ts` exports no `estimateContext` | The stats line uses the same base: the newest assistant entry's `usage.totalTokens` after the newest head marker. "Usage and Cost" (README L1012) is spend, not context. | Task 6 |
| pi-ai models and thinking | 1.6.1 and 1.7.0 `dist/models.d.ts` L151 `getModels(provider)`, L278–279 `getSupportedThinkingLevels`, `clampThinkingLevel`; `dist/types.d.ts` L667–685 (`contextWindow`) | Listed (and identical in 1.7.0): 18 Anthropic models, e.g. `claude-haiku-5-5` (1,000,000 tokens; `off, low, medium, high, xhigh, max`) and `claude-sonnet-5-5` (`low … max`, no `off`). Both send `effort` (`compat.forceAdaptiveThinking`). | Tasks 5, 8, 9 |
| Flutter drawer | 3.50.1 `material/navigation_drawer.dart` L37–48 (example in a `Scaffold`), L56–70 (`header`, `footer`, `children`, `selectedIndex`); `scaffold.dart` L1843 `drawer`; `action_buttons.dart` L322 `DrawerButton`; `material_localizations.dart` L1074 `Open navigation menu` | `NavigationDrawer` in `Scaffold.drawer`, with `NavigationDrawerDestination`s plus custom children (dividers, rows) in one lazily built list. The app stays on `package:flutter/material.dart` (see `shell.dart`'s note on `material_ui`). | Task 7 |
| Flutter list item state | 3.50.1 `widgets/scroll_view.dart` L1483–1586 (`ListView.separated(findItemIndexCallback:)`) | Without it, rows inserted below shift indices and keyed rows are rebuilt; with it, they keep their state. | Task 1 |
| a2ui_flutter `CheckBox` | 0.5.0 `lib/src/catalog/basic/check_box.dart` L25–39, `write_back.dart` L28–34; GitHub `main` identical (diffed) | By design, "a literal `value` renders it disabled". Only a path binding is writable. | Task 2 |
| `@a2ui/agent` Express | 0.2.1 `parseResponse`, run on `CheckBox("Milk", false)` | Compiles to `"value": false` (a literal); `$/milk` gives `{"@path": "/milk"}`. The generated `components.md` L17 never says to bind a CheckBox, unlike ChoicePicker (L27, "should be bound"). | Task 2 |
| a2ui_flutter `DateTimeInput` | 0.5.0 `date_time_input.dart` L120–140; `main` identical | Without `min`/`max`, the picker spans `DateTime(1)`…`9999-12-31`. | Task 2 |
| Flutter `YearPicker` | 3.50.1 and `master` `material/calendar_date_picker.dart` L1461–1467 (`_scrollOffsetForYear`), L1612–1641 (`_YearPickerGridDelegate`) | The initial offset assumes 52 px rows and 3 columns, but the grid grows rows with text scale and drops to 2 columns above 1.65. **Not fixed on master.** | Task 2 |

## Root causes (found while writing this plan)

Each was checked with widget probes on Flutter 3.50.1 against a scratch copy of `ui/` (not committed).

- **4a, long text scrolls in its bubble.**
  - Every feed row sits in `AgentContentFrame`. It caps the height at `min(560 dp, 60 %)` and scrolls inside (`agent_frame.dart` L9–12 and L45–56; ruling 1d-R8). Text rows are framed too (`conversation_page.dart` L291, L419, L451), so a drag on a long answer scrolls the bubble.
  - 1d-R8's reason is that "a box's border is always on screen before actions are forwarded", and a text row forwards no actions. Text rows (user, assistant, streaming, the failure line) lose the cap; surfaces and tool rows keep it.
- **4b, checklist items cannot be toggled.** Two causes:
  1. **By upstream design** (`check_box.dart` L27: "A literal `value` renders it disabled"). Express turns `CheckBox("Milk", false)` into a literal, and nothing in the generated a2ui skill says to bind input values. In the probes, a literal CheckBox is disabled, while bound ones toggle, absolute (`$/eggs`) and in a `_template` (`$done`) alike.
  2. **A PiDroid bug.** The conversation's `ListView.separated` has no `findItemIndexCallback`. When a row appears below (streamed text, the next turn), each `InlineSurface` changes index and is rebuilt, which drops what the user ticked. In the probe, a toggled box read `true`, then `false` after a streaming push, and stayed `true` with the callback.
  - Upstream report for the owner: the basic catalog's CheckBox (and TextField, Slider, DateTimeInput) `value` description should say to bind it to a data path to be editable, as ChoicePicker's does. The renderers also differ: web_core's `<input>` toggles visually with no write, while a2ui_flutter disables it.
- **4c, the year list starts at 1906.** This is a Flutter framework bug, made much worse by a2ui_flutter's default range.
  - `_scrollOffsetForYear` ignores text scaling (see the table above). With `firstDate` `DateTime(1)`, the error is about 600 rows. The probes' first visible year: 2020 at text scale 1.0, 1966 at 1.15, 1918 at 1.3 and 1147 at 2.0. The owner's 1906 matches a scale near 1.35.
  - With a default range of today ± 100 years: 2019, 2016, 2013, 1978.
  - Upstream reports for the owner:
    - **Flutter:** the YearPicker's initial scroll offset ignores text scale and the 2-column layout (repro: `DatePickerDialog(firstDate: DateTime(1))` with `TextScaler.linear(1.3)`);
    - **a2ui_flutter:** a bounded default range when `min`/`max` are absent.
- **3, duplicate web prompts.**
  - (a) `request_grant` for a URL mints an exact grant for that one URL (`broker/approvals.rs` `answer`, `p => Target::Exact(p)`). Its result, though, reads `Granted net:<origin>` (`request-grant/index.ts` `capabilityName`), which tells the model the site is granted, so its next fetch of any other URL string asks again.
  - (b) Exact grants never cover a redirect hop (ruling B3, `Broker::covered_by`), so a same-site redirect fails `CapabilityRequired`, and the model's fetch of the new URL asks again.
  - Task 3's first test replays the owner's report with the same URL. If it passes before the change, the second prompt was for a different URL string; the implementer records that in the task's commit message.
  - Also, the `request_grant` row has no tool view, so the fallback row prints its `capability` object as JSON (`overlay.dart` `argsSummary`).

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2b apply unchanged**, among them:
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests (`test-key` against loopback mocks);
  - the runcloud CLI on API 36 for the emulator (`CLAUDE.md`);
  - frb API without data enums or `u64`;
  - trusted UI rules (Rust text only on cards; agent text inside `AgentContentFrame`);
  - commits with explicit paths, never `git add -A` (P23), only on branch `claude/fervent-cannon-lvas0s`.
- **No stored format changes.** `policy.db` stays as it is: a site grant is an ordinary `Target::Any` row, which the schema already has. There is no migration code (CLAUDE.md).
- **No new dependency.** Secrets never enter JS. Only a Rust-built trusted card can grant.
- **Keep it simple.**
  - One provider (OD-30).
  - The model and level are per conversation (upstream's `pi.agent`); there is no new settings store.
  - No per-message actions.

### Caps and values

| What | Value |
|---|---|
| Thinking levels Rust accepts (`THINKING_LEVELS`) | `off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max` (pi-ai `ModelThinkingLevelSchema`) |
| Model ids Rust accepts | 1–64 characters of `[A-Za-z0-9._:-]` |
| `models()` result | at most 200 models; `name` at most 128 characters, card-unsafe characters replaced; levels filtered to `THINKING_LEVELS` |
| Stats strings from the runtime (`FeedAgent`) | at most `MAX_UI_ID` (256) characters each, card-unsafe characters replaced; a token count outside `0..=MAX_SAFE_INTEGER` becomes absent |
| `DateTimeInput` default range | today − 100 years to today + 100 years (`dateRangeYears = 100`), only when the agent gave no `min` or `max` |
| Text rows | uncapped (`AgentContentFrame(capped: false)`); surfaces and tool rows keep `min(560 dp, 60 %)` |

### Copy (exact)

| Where | Text |
|---|---|
| Drawer | header `PiDroid`; destinations `Home`, `Inbox`, `Chat`, `Settings`; button `New conversation`; search hint `Search conversations` |
| App bar title | `Home`, `Inbox`, `Settings`; Chat shows the conversation title (`Untitled` when empty) |
| Stats line | `<model name> · thinking <level> · <used> / <window>`; unknown used: `–`. Tokens: under 1,000 as is; then one decimal with `k` or `M`, and a `.0` dropped (`999`, `1k`, `12.3k`, `1M`, `1.5M`) |
| Picker sheet | title `Model`; section `Thinking`; each level shown by its id |
| Card buttons, page request (`site_allowed`) | `Deny`, `Allow this page`, `Allow this site` |
| Site card coverage line (Task 4, carry-over: a site grant covers every method) | `"Allow this site" covers any request to <origin> <duration>, not just this page.`, `<duration>` the site answer's: `for 1 hour` (its default, owner 2026-12-02), or what the user picked: `for this call only`, `until you revoke it` (final fix #3; was without `<duration>`) |
| Card buttons, other requests | `Deny`, `Allow` (unchanged) |
| `request_grant` view | displayName `Permission request`, icon `key`, summary `{args.reason}`, components: one `Text` bound to `/details/asked` (`Asked for <capability>`; final fix #4, was `/details/capability`) |
| `request_grant` result (final fix #4, was `Granted <capability>. Retry the original call.`) | `The user answered. Retry the original call.`, and for `net` with a URL ` If they allowed only that page, other URLs still need approval.` |
| `web_fetch` description, replacing its last two sentences | `Each URL needs the user's approval: they may allow that page or the whole site. A redirect within an allowed site is followed; a redirect to a page or site they have not allowed fails with CapabilityRequired: then fetch the new URL, or ask with request_grant.` |
| `request_grant` description, appended | ` For a web page, the user may allow just that page or the whole site.` |
| Catalog note (appended to `PIDROID_NOTES`) | `\nAn input (TextField, CheckBox, ChoicePicker, Slider, DateTimeInput) can be changed by the user only when its value is bound to a data path ($/path, or $name in a template); a literal value shows it read-only.` |
| Errors (`invalid`) | `unknown model <id>`; `unknown thinking level <level>`; `approval <id> is not for a web page: it cannot be allowed for its site` |

## Review Focus

1. **A site grant meets a redirect to another origin.** The hop is still refused with `CapabilityRequired: net:<other>`, nothing reaches the other server, and no card appears. *Task 3: `site_grant_does_not_cover_other_origin_redirect`.*
2. **The model is changed while a call waits on an approval.** The answer resumes the run, and the next request uses the new model (upstream: "applies from the next request"); nothing errors. *Task 5: `configure_while_parked_applies_next_request`.*
3. **A forged or huge stats push** (a 10 KB model name with U+202E, a negative token count) is capped and cleaned in Rust, and the UI shows it on one line. *Task 6: `agent_stats_capped`; Task 8: `stats_line_one_line`.*
4. **A route arrives while the drawer is open** (`inbox` from a notification, `chat:<id>` from an agent notification). The drawer closes and the target shows. *Task 7: `inbox_route_closes_drawer`.*
5. **The user ticks an inline checklist, then the answer streams and another turn arrives.** The ticks stay. *Task 1: `inline_surface_state_survives_rows_below`.*

---

## File structure

| Path | Change |
|---|---|
| `ui/lib/agent_frame.dart` | `AgentContentFrame.capped` |
| `ui/lib/conversation/conversation_page.dart` | uncapped text rows; `findItemIndexCallback`; no `onBack` AppBar; `ChatStatsLine` on top; `onAnswer` with `site` |
| `ui/lib/catalog.dart` | `DateTimeInput` wrapped (`boundedDateTimeInput`) |
| `runtime-js/src/builtins/a2ui/catalog.ts` | `PIDROID_NOTES` line |
| `core/pidroid-core/src/broker/approvals.rs`, `broker/mod.rs` | `ApprovalAnswer::AllowSite`, `PendingApproval.site_allowed` |
| `core/pidroid-core/src/ui/api/{approval,types,mod}.rs`, `ui/inbox.rs`, `ui/app.rs`, `ui/conversation.rs`, `agent.rs` | `site` answer; `UiApproval.site_allowed`; `UiModel`, `UiChatAgent`, `UiLive.agent`; `models`, `configure_conversation` |
| `core/pidroid-core/src/a2ui.rs` | `TOOL_VIEW_ICONS` + `key` |
| `runtime-js/src/harness-adapter.ts`, `entry.ts`, `ui-feed.ts` | `models`, `configureConversation`, inheritance in `createConversation`, `FeedAgent` |
| `runtime-js/src/builtins/request-grant/{index.ts,package.json}`, `web-fetch/index.ts`, `agent-docs/docs/extensions.md` | details and view; descriptions; icon list |
| `ui/lib/trusted/approval_card.dart`, `lib/gateway/{gateway,rust_gateway}.dart`, `lib/inbox/inbox_page.dart`, `lib/shell.dart`, `lib/conversation/tool_view.dart` | page/site buttons; gateway calls; `key` icon |
| `ui/lib/shell.dart`, `ui/lib/shell_drawer.dart` (new), `ui/lib/conversation/conversation_list_page.dart` | drawer shell; `ConversationListPage` removed, its helpers kept |
| `ui/lib/conversation/model_picker.dart` (new) | `ChatStatsLine`, `showModelPicker`, `formatTokens` |
| `ui/test/*` | as each task says; `fake_gateway.dart`, `chat_fixtures.dart` |
| `ui/integration_test/app_test.dart`, `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`, `docs/testing/user-journeys.md` | journeys |

`ui/lib/src/rust/*` and `core/pidroid-core/src/frb_generated.rs` are regenerated with `flutter_rust_bridge_codegen generate` wherever a task changes `crate::ui::api` (Tasks 3, 5, 6).

---

### Task 0: A transpile-phase time cap is transient (carried from the plan 2b final review)

**Files:** Modify `core/pidroid-core/src/agent.rs` (`load_version`, ~2250), `core/pidroid-core/src/ext/tests.rs` (~182), `docs/superpowers/plans/2026-12-01-pidroid-v2-phase2b-rulings.md` (M1 ruling text). Test: `tests/ext_loader.rs`, `tests/ext_tests.rs`, `tests/ext_retest.rs`.

**Interfaces:** Consumes `Loaded::Unavailable`, `TestError::ConverterFailed`, `EXT_LOAD_TIMEOUT`, `SandboxLimits::wall`.

- [ ] **Step 1: Write the failing tests.**
  - `ext_loader.rs` `slow_transpile_at_load_keeps_the_version`: a converter that stalls past the load cap during transpile → the version stays active and unloaded, no notice, no turn-off; the next start (fast converter) loads it.
  - `ext_tests.rs` `slow_transpile_is_converter_failed`: a transpile past the wall → `TestError::ConverterFailed`; a sandbox job past the wall still → `Failed("its tests did not finish within 30 s")`.
  - `ext_retest.rs` `slow_transpile_retest_stays_active`: re-test whose transpile hits the wall → version stays active, records the M2 load error, no `ExtensionFailed` notice.
- [ ] **Step 2: Run them; confirm they fail.**
- [ ] **Step 3: Implement.** In `load_version`, a cap hit while preparing → `Loaded::Unavailable("its files are still being prepared; …")`; only a cap hit during `load_module`/`install` turns the version off. In `ExtTests::run`, a cap hit while preparing → `TestError::ConverterFailed(…)`. Update the M1 ruling text.
- [ ] **Step 4: Verify.** `scripts/test.sh`.
- [ ] **Step 5: Commit.**

### Task 1: The feed sizes text to content and keeps row state

Bugs 4a and 4b (the PiDroid part).

**Files:**
- Modify: `ui/lib/agent_frame.dart`, `ui/lib/conversation/conversation_page.dart` (`_UserBubble`, `_Assistant`, the failure line, `ListView.separated`)
- Test: `ui/test/agent_frame_test.dart`, `ui/test/conversation_test.dart`, `ui/test/inline_surface_test.dart`

**Interfaces:**
- Produces: `const AgentContentFrame({super.key, required Widget child, bool capped = true})`. With `capped: false`, there is no `ConstrainedBox`, `Scrollbar` or inner `SingleChildScrollView`; the border, clip and 8 dp padding stay.

- [ ] **Step 1: Write the failing tests.**
  - `agent_frame_test.dart` `uncapped_frame_sizes_to_content`: as `frame_caps_height`, but with `capped: false`. The frame's height is greater than 3000, and `find.descendant(of: frame, matching: find.byType(SingleChildScrollView))` finds nothing.
  - `conversation_test.dart` `long_assistant_text_scrolls_the_feed`: the view is 400×800, with an assistant item of 300 lines (`'line $i\n'`). Drag 300 px up, starting on the assistant text. The feed's `Scrollable` (the `ListView`'s) has moved off its start position, and no `SingleChildScrollView` is inside the assistant's `AgentContentFrame`.
  - `inline_surface_test.dart` `inline_surface_state_survives_rows_below`: a `render_ui` item with `CheckBox` `Milk` bound to `/milk` (`false`). Tap it: the `Checkbox` reads `true`. Push `live(streaming: 'typing')`, then a conversation with one more user item. After each push it still reads `true`.
  - `conversation_test.dart` `surfaces_stay_capped`: a `render_ui` item 3000 px tall stays at most `min(560, 0.6 × 800)` high.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/agent_frame_test.dart test/conversation_test.dart test/inline_surface_test.dart`. Expected: the first three FAIL; `surfaces_stay_capped` passes already.
- [ ] **Step 3: Implement.**
  - `capped` in the frame. `_UserBubble`, `_Assistant` (streaming included) and the failure line pass `capped: false`.
  - `ListView.separated(findItemIndexCallback: …)` maps an entry's `key` to its reversed index (`entries.length - 1 - i`), or `null` when it is unknown.
  - Update the frame's doc comment: the cap applies to boxes that forward actions (1d-R8).
- [ ] **Step 4: Verify.** The same command passes.
- [ ] **Step 5: Commit.** `git add ui/lib/agent_frame.dart ui/lib/conversation/conversation_page.dart ui/test/agent_frame_test.dart ui/test/conversation_test.dart ui/test/inline_surface_test.dart && git commit -m "fix(ui): text rows size to content; feed rows keep their state when rows are added below"`.

### Task 2: A2UI inputs: bind-to-edit guidance and the date picker's year list

Bugs 4b (the guidance) and 4c.

**Files:**
- Modify: `runtime-js/src/builtins/a2ui/catalog.ts` (`PIDROID_NOTES`), `ui/lib/catalog.dart`
- Test: `runtime-js/test/a2ui.test.mjs`, `ui/test/catalog_test.dart`

**Interfaces:**
- Produces, in `ui/lib/catalog.dart`:

```dart
/// Years before and after today that a DateTimeInput without `min`/`max` spans.
const dateRangeYears = 100;
/// Upstream's DateTimeInput [upstream] with `min`/`max` defaulted (when absent, for a date input)
/// to today ± [dateRangeYears], as `YYYY-MM-DD`.
ComponentWidgetBuilder boundedDateTimeInput(ComponentWidgetBuilder upstream, {DateTime Function() now = DateTime.now});
```

  It builds `ComponentProps({...props, 'min': …, 'max': …})` and calls `upstream`. Absent props read as `ResolvedBinding(null)`, so it tests `props.string('min') == null`, not `props['min'] == null`. A time-only input (`enableTime` without `enableDate`) passes through unchanged.

- [ ] **Step 1: Write the failing tests.**
  - `a2ui.test.mjs` `inputs_note_in_guidelines`: `skillFiles()["guidelines.md"]` contains `can be changed by the user only when its value is bound to a data path`.
  - `catalog_test.dart`:
    - `year_list_near_today_at_large_text`: the view is 1080×2400 at 2.625 dpr, with `TextScaler.linear(1.3)`. A surface holds a `DateTimeInput` with `enableDate` bound to `/d`. Open it and switch to the year grid (`Icons.arrow_drop_down`). The visible years include `DateTime.now().year`.
    - `explicit_range_kept`: with `min` `2020-01-01` and `max` `2020-12-31`, the `DatePickerDialog`'s `firstDate` and `lastDate` are 2020-01-01 and 2020-12-31.
    - `literal_checkbox_is_read_only`: documents upstream's design. A literal `value: false` gives a `Checkbox` with `onChanged == null`.
    - Update `upstream_date_time_input`, which now expects the replaced builder (`isNot(same(...))`), and `catalog_keeps_basic_components`, which adds `DateTimeInput` to the replaced list.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && node --test test/a2ui.test.mjs` and `cd ui && flutter test test/catalog_test.dart`. Expected: FAIL (`literal_checkbox_is_read_only` passes).
- [ ] **Step 3: Implement.** Append the catalog note (Copy table). Add `'DateTimeInput': boundedDateTimeInput(basic.components['DateTimeInput']!.builder)` to `pidroidCatalog`'s `builders`. Update the class comment's DateTimeInput paragraph: the range, and why (Flutter's `YearPicker` offset).
- [ ] **Step 4: Verify.** Both commands pass. Also `flutter test test/a2ui_conformance_test.dart` passes (the catalog document is unchanged except for its instructions).
- [ ] **Step 5: Commit.** `git add runtime-js/src/builtins/a2ui/catalog.ts runtime-js/test/a2ui.test.mjs ui/lib/catalog.dart ui/test/catalog_test.dart && git commit -m "fix(a2ui): say inputs need a bound value; DateTimeInput defaults to today ± 100 years"`. In the commit body, add the two upstream reports for the owner (Root causes, 4b and 4c).

### Task 3: "Allow this site" in the broker

**Files:**
- Modify: `core/pidroid-core/src/broker/approvals.rs` (`ApprovalAnswer`, `answer`, `pending`), `core/pidroid-core/src/ui/api/approval.rs`, `ui/api/types.rs` (`UiApproval`), `ui/inbox.rs` (`approval_view`), the frb output
- Test: `core/pidroid-core/tests/broker.rs`, `core/pidroid-core/tests/web_fetch.rs`

**Interfaces:**
- Produces:

```rust
pub enum ApprovalAnswer {
    Allow(GrantScope),
    /// Allow a page request (`net` with `Params::Net`) for its whole origin: mints `net:<origin>`
    /// with `Target::Any` in `scope` (`Once`: a lease on the call). Refused (`InvalidGrant`) for any
    /// other request; `Once` on a `request_grant` card is `OnceNotAllowed`, as for `Allow`.
    AllowSite(GrantScope),
    Deny(GrantScope),
}
// PendingApproval and UiApproval:
pub site_allowed: bool, // the request is `net` with `Params::Net`
// crate::ui::api::approval:
pub async fn answer_approval(id: String, allow: bool, scope: UiScope, site: bool) -> Result<(), UiError>;
// allow && site → AllowSite(scope); !allow ignores `site`.
```

  JNI `answer_approval` (notification actions) gains "Allow site once" (owner answer 3, see Owner questions); "Allow once" stays this page, once.

- [ ] **Step 1: Write the failing tests.**
  - `broker.rs`:
    - `allow_site_mints_origin_grant`: gate task `t1` for `net_url(o, o/a)`, which asks. `AllowSite(OneHour)`. Then gate task `t2` for `net_url(o, o/b)`: `Allow`. `admin().list()` has one grant: `net:<o>`, `Target::Any`, scope `1h`.
    - `allow_site_once_lease_covers_origin`: `AllowSite(Once)`, then open the lease. `authorize(net_url(o, o/b), Some(&lease))` is `Ok`. Another task's authorize is `Required`.
    - `allow_site_refused_for_non_page_request`: for a `files_write` approval and a `net_origin` approval, `answer(AllowSite(Always))` is `InvalidGrant` with the copy text. Both stay pending.
    - `allow_site_once_refused_on_request_grant`: tool `request_grant`, `net_url`, `AllowSite(Once)` gives `OnceNotAllowed`.
    - `pending_marks_page_requests`: `site_allowed` is true for `net_url`, false for `net_origin` and `files_write`.
  - `web_fetch.rs`:
    - `request_grant_page_then_fetch_asks_once`: the owner's report. The model calls `request_grant` `{capability: {kind: net, origin: PAGE, url: PAGE/a}, reason}`, then `web_fetch PAGE/a`, then hello. Answer the one card `Allow(OneHour)`. After `resume`: no approval is pending, and the results are `The user answered. Retry the original call. If they allowed only that page, other URLs still need approval.` (final fix #4; was `Granted net:http://page.test. …`) and `HTTP 200 http://page.test/a …`. The page server got one request.
    - `request_grant_site_covers_other_pages`: as above, but the answer is `AllowSite(Always)` and the fetch is `PAGE/b`. No second card.
    - `site_once_covers_same_origin_redirect`: as `same_origin_redirect_after_once` (`/a` redirects 302 to `/b`), answered `AllowSite(Once)`. The last result is `HTTP 200 http://page.test/b (text/plain)\nb`, and the paths are `["/a", "/b"]`.
    - `site_grant_does_not_cover_other_origin_redirect`: as `redirect_to_other_origin_is_refused`, after `AllowSite(Always)` on the card. The result starts `CapabilityRequired: net:<other>`, and the other server got nothing.
    - `same_origin_redirect_after_once` stays: a page grant still refuses the hop.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test broker --test web_fetch`. Expected: compile errors, then FAIL. If `request_grant_page_then_fetch_asks_once` passes on the unchanged code, note in the commit message that the owner's second prompt was for a different URL string (Root causes 3a).
- [ ] **Step 3: Implement.**
  - In `answer`, `AllowSite` checks the stored request (`Params::Net`, or the error) before writing anything. It then records the answer as `allow`, like `Allow`, and inserts a `Target::Any` grant on the request's capability.
  - `pending` sets `site_allowed`. Map it in `approval_view` and `answer_approval`.
  - Regenerate frb.
- [ ] **Step 4: Verify.** Step 2's command passes, and so do `--test approvals` and `--test open_url` (unchanged behaviour).
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/broker/approvals.rs core/pidroid-core/src/ui/api/approval.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/ui/inbox.rs core/pidroid-core/src/frb_generated.rs ui/lib/src/rust core/pidroid-core/tests/broker.rs core/pidroid-core/tests/web_fetch.rs && git commit -m "feat(broker): Allow this site: a page approval can grant its whole origin, redirects within it included"`.

### Task 4: The page/site card, the request_grant view and the tool descriptions

**Files:**
- Modify:
  - `ui/lib/trusted/approval_card.dart`, `ui/lib/gateway/{gateway,rust_gateway}.dart`, `ui/lib/conversation/conversation_page.dart`, `ui/lib/inbox/inbox_page.dart`, `ui/lib/shell.dart` (`_LinkApproval`), `ui/lib/conversation/tool_view.dart` (`toolViewIcon`);
  - `runtime-js/src/builtins/request-grant/{index.ts,package.json}`, `runtime-js/src/builtins/web-fetch/index.ts`, `runtime-js/agent-docs/docs/extensions.md` (the icon list);
  - `core/pidroid-core/src/a2ui.rs` (`TOOL_VIEW_ICONS`).
- Test:
  - `ui/test/approval_card_test.dart`, `ui/test/inbox_test.dart`, `ui/test/tool_view_test.dart`, `ui/test/fake_gateway.dart`, `ui/test/chat_fixtures.dart`, and every `UiApproval(` in `ui/test` and `ui/integration_test` (`siteAllowed:`);
  - `runtime-js/test/tool-views.test.mjs`, `runtime-js/test/web-fetch.test.mjs`;
  - `core/pidroid-core/tests/approvals.rs` (`request_grant_flow`).

**Interfaces:**
- Consumes: Task 3's `answer_approval(…, site)` and `UiApproval.siteAllowed`.
- Produces:
  - `ApprovalCard.onAnswer: Future<void> Function(bool allow, UiScope scope, bool site)`;
  - `Gateway.answerApproval(String id, {required bool allow, required UiScope scope, bool site = false})`. The FakeGateway records `answerApproval(<id>, allow: <b>, scope: <name>)` with `, site: true` appended only when it is set.
  - `request_grant`'s result carries `details: { capability: "<name>" }`.
  - `TOOL_VIEW_ICONS` = `["file", "search", "web", "share", "open", "bell", "ui", "tool", "key"]`, and `toolViewIcon('key')` is `Icons.vpn_key_outlined`.

- [ ] **Step 1: Write the failing tests.**
  - `approval_card_test.dart`:
    - `page_request_offers_page_and_site`: `netApproval()` (now `siteAllowed: true`) shows `Allow this page` and `Allow this site`, and no `Allow`. Tapping `Allow this site` answers `(true, UiScope.once, true)`; `Allow this page` answers `(true, once, false)`; `Deny` answers `(false, once, false)`. The buttons sit in a `Wrap`, so at 320 dp nothing overflows (`tester.takeException()` is null).
    - `other_requests_offer_allow`: `fsApproval()` shows `Allow` only.
  - `inbox_test.dart` `site_answer_from_inbox`: `calls` contains `answerApproval(apr_net, allow: true, scope: once, site: true)`.
  - `tool_view_test.dart` `request_grant_row_uses_view`: a done `request_grant` item (args `{"capability":{"kind":"net","origin":"https://a.example","url":"https://a.example/x"},"reason":"read the docs"}`, details `{"capability":"net:https://a.example","_pidroid":{"ext":"request-grant","ver":"1.0.0"}}`), with the built-in views loaded as `all_built_views_render` loads them. It shows `Permission request`, `read the docs` and `net:https://a.example`, and no text containing `{"kind"`.
  - `tool-views.test.mjs` `builtin_views_collected`: `views["request-grant@1.0.0"].request_grant` deep-equals the Copy table's view.
  - `web-fetch.test.mjs` `tool_view`: the description matches `/they may allow that page or the whole site/`.
  - `approvals.rs` `request_grant_flow`: the last tool result's details (a `tool_details` helper copied from `web_fetch.rs`) are `{"capability": "net:<origin>", "_pidroid": {"ext": "request-grant", "ver": "1.0.0"}}`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm test`, `cd core && cargo test -p pidroid-core --features test-hooks --test approvals --test tool_views`, and `cd ui && flutter test`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The card buttons follow the Copy table. `Allow this page` is a `FilledButton` and `Allow this site` a `FilledButton.tonal`.
  - Thread `site` through every `onAnswer`.
  - Add the view, the details, the descriptions and the icon.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Commit every file above by path, with `-m "feat(ui): page or site on web approval cards; request_grant gets a tool view"`.

### Task 5: Models and per-conversation configure

**Files:**
- Modify: `runtime-js/src/harness-adapter.ts` (`models`, `configureConversation`, `createConversation`), `runtime-js/src/entry.ts`, `core/pidroid-core/src/agent.rs`, `core/pidroid-core/src/ui/app.rs`, `core/pidroid-core/src/ui/api/{mod,types}.rs`, the frb output
- Test: `core/pidroid-core/tests/models.rs` (new)

**Interfaces:**
- Produces (JS):

```ts
export type ModelInfo = { id: string; name: string; contextWindow: number; thinkingLevels: string[] };
/** pi-ai's models of the configured provider (`bootModels.getModels(provider)`), with `getSupportedThinkingLevels`. */
export function models(): ModelInfo[];
/**
 * `conversation.configure({ model: { provider, modelId }, thinkingLevel: clampThinkingLevel(model, level) })`; resolves the
 * applied pair. Unknown model: throws `UnknownModel: <id>`; unknown conversation: `NotFound: …`.
 */
export async function configureConversation(id: string, change: { modelId: string; thinkingLevel: string }): Promise<{ modelId: string; thinkingLevel: string }>;
// createConversation(): the new conversation's agent is `agentOptions` with the `model` and `thinkingLevel` stored in the
// shown conversation's `pi.agent`, when set (Owner question 1).
```

- Produces (Rust):

```rust
pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
pub struct ModelInfo { pub id: String, pub name: String, pub context_window: u64, pub thinking_levels: Vec<String> }
impl Agent {
    pub async fn models(&self) -> Result<Vec<ModelInfo>, AgentError>;
    pub async fn configure_conversation(&self, id: &str, model_id: &str, thinking_level: &str) -> Result<(String, String), AgentError>;
}
impl App {
    pub async fn models(&self) -> Result<Vec<UiModel>, AppError>;
    /// `invalid`: a bad id, an unknown level (before any runtime call), `UnknownModel:` → `unknown model <id>`, `NotFound:` → `no such conversation`.
    pub async fn configure_conversation(&self, id: &str, model_id: &str, thinking_level: &str) -> Result<(), AppError>;
}
pub struct UiModel { pub id: String, pub name: String, pub context_window: i64, pub thinking_levels: Vec<String> }
// crate::ui::api:
pub async fn models() -> Result<Vec<UiModel>, UiError>;
pub async fn configure_conversation(conversation_id: String, model_id: String, thinking_level: String) -> Result<(), UiError>;
```

  Rust caps `models()` per Caps and values, and checks model ids against the allowed characters.

- [ ] **Step 1: Write the failing tests** in `tests/models.rs` (`App` over a running agent, as `tests/conversations.rs` `running` does):
  - `models_list_anthropic`: the list holds `claude-haiku-5-5` (`Claude Haiku 5.5`, 1,000,000, `[off, low, medium, high, xhigh, max]`) and `claude-sonnet-5-5` (`[low, medium, high, xhigh, max]`).
  - `configure_reaches_next_request`: configure the shown conversation to `claude-sonnet-5-5` and `high`, then submit. The recorded model request body contains `"model":"claude-sonnet-5-5"` and `"effort":"high"`.
  - `configure_clamps_level`: `claude-haiku-5-5` with `minimal` gives `Agent::configure_conversation` `== ("claude-haiku-5-5", "low")`, as pi-ai's `clampThinkingLevel` does.
  - `configure_refuses_unknown`: a model `claude-nope` is `Invalid("unknown model claude-nope")`; a level `huge` is `Invalid("unknown thinking level huge")`; a conversation `999` is `Invalid("no such conversation")`.
  - `configure_while_parked_applies_next_request`: a `write` to `/files` parks on its card. Configure to sonnet, then answer `Allow(Once)`. The request after the tool result carries `claude-sonnet-5-5`.
  - `new_conversation_inherits_shown_choice`: after configuring to sonnet and `high`, `new_conversation()` and a submit there send `claude-sonnet-5-5` and `"effort":"high"`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test models`. Expected: compile errors.
- [ ] **Step 3: Implement.** The JS calls upstream as the interfaces say; Rust validates, then calls `models` and `configureConversation` through `Agent::call`. Regenerate frb.
- [ ] **Step 4: Verify.** Step 2's command passes. Run `cd runtime-js && npm run typecheck && npm test`.
- [ ] **Step 5: Commit.** Commit the files above by path, with `-m "feat: per-conversation model and thinking level through Durable's configure"`.

### Task 6: Chat stats in the feed

**Files:**
- Modify: `runtime-js/src/ui-feed.ts`, `runtime-js/src/harness-adapter.ts` (`boot` sets the describer), `core/pidroid-core/src/ui/conversation.rs` (`FeedLive.agent`, `FeedAgent`, `live_from`), `core/pidroid-core/src/ui/api/types.rs` (`UiChatAgent`, `UiLive.agent`), the frb output
- Test: `runtime-js/test/ui-feed.test.mjs`, `core/pidroid-core/src/ui/conversation.rs` (unit), `core/pidroid-core/tests/ui_conversation.rs`, `ui/test/fake_gateway.dart`, `ui/test/chat_fixtures.dart` (`live(agent:)`)

**Interfaces:**
- Produces (JS):

```ts
export type FeedAgent = { modelId: string; modelName: string; thinkingLevel: string; contextTokens?: number; contextWindow?: number };
export type ModelDescriber = (provider: string, modelId: string) => { name: string; contextWindow: number } | undefined;
export function setModelDescriber(describe: ModelDescriber | undefined): void;
/**
 * `pi.agent`'s model (absent: undefined) and level (absent: "off"); `contextTokens`: `usage.totalTokens` of the newest
 * `pi.assistant` entry after the newest entry with a `head` marker (none after it: absent).
 */
export function shapeAgent(view: { docs: Readonly<Record<string, unknown>>; entries: readonly EntryRecord[] }, describe: ModelDescriber | undefined): FeedAgent | undefined;
// FeedLive gains `agent?: FeedAgent`, set by runFeed's push.
```

- Produces (Rust): `UiChatAgent { model_id: String, model_name: String, thinking_level: String, context_tokens: Option<i64>, context_window: Option<i64> }` and `UiLive.agent: Option<UiChatAgent>`. `FeedLive` gets `#[serde(default)] agent: Option<FeedAgent>` under `deny_unknown_fields`, capped by `FeedLive::cap`.

- [ ] **Step 1: Write the failing tests.**
  - `ui-feed.test.mjs`:
    - `agent_stats_from_docs_and_usage`: docs `{"pi.agent": {model: {provider: "anthropic", modelId: "claude-haiku-5-5"}}}`, entries user and assistant (`usage.totalTokens` 1234), and a describer from pi-ai. The result deep-equals `{modelId: "claude-haiku-5-5", modelName: "Claude Haiku 5.5", thinkingLevel: "off", contextTokens: 1234, contextWindow: 1000000}`.
    - `agent_stats_after_compaction_unknown`: the newest assistant entry comes before an entry with `head` set, so there is no `contextTokens`.
    - `agent_stats_absent_without_model`: no `pi.agent` model gives `undefined`.
  - `conversation.rs` unit `agent_stats_capped`: a push whose `modelName` is 10 KB with U+202E and whose `contextTokens` is −5 parses. The name is at most 256 characters with no U+202E, and the tokens are `None`.
  - `ui_conversation.rs` `push_carries_agent_stats`: after one hello turn, the next `watch_live` value's `agent` is `UiChatAgent { model_id: "claude-haiku-5-5", model_name: "Claude Haiku 5.5", thinking_level: "off", context_tokens: Some(13), context_window: Some(1_000_000) }`. The hello fixture's usage is 10 in and 3 out. After `configure_conversation(id, "claude-sonnet-5-5", "high")`, a later value shows sonnet and `high`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && node --test test/ui-feed.test.mjs` and `cd core && cargo test -p pidroid-core --features test-hooks --lib ui::conversation --test ui_conversation`. Expected: FAIL.
- [ ] **Step 3: Implement.** Pass `view` to `shapeAgent` in `runFeed`. `boot` sets the describer from `bootModels.getModel`. Regenerate frb, and add `agent` to the Dart fixtures.
- [ ] **Step 4: Verify.** Step 2's commands pass, and `cd ui && flutter test` passes.
- [ ] **Step 5: Commit.** Commit by path, with `-m "feat: the feed carries the shown conversation's model, thinking level and context use"`.

### Task 7: Navigation drawer instead of the bottom bar

**Files:**
- Create: `ui/lib/shell_drawer.dart`
- Modify: `ui/lib/shell.dart`, `ui/lib/conversation/conversation_list_page.dart` (`ConversationListPage` removed; `ConversationTitle`, `relativeTime` and `_RenameDialog` kept; `_actions` becomes `conversationActions`), `ui/lib/conversation/conversation_page.dart` (`onBack` and its AppBar removed)
- Test: `ui/test/shell_test.dart`, `ui/test/conversation_list_test.dart` (re-targeted at `ShellDrawer`, same test names), `ui/test/composer_test.dart` (navigation by drawer)

**Interfaces:**
- Produces:

```dart
/// The shell's destinations, in drawer order (was `_Tab`).
enum ShellTab { home, inbox, chat, settings }

class ShellDrawer extends StatefulWidget {
  const ShellDrawer({super.key, required this.gateway, required this.selected, required this.approvals,
      required this.shownId, required this.onDestination, required this.onOpen, this.onRequest, this.onRequestFailed});
  final Gateway gateway;
  final ShellTab selected;
  final int approvals;                    // badge on Inbox
  final String? shownId;                  // its row is `selected`
  final ValueChanged<ShellTab> onDestination;
  final void Function(String id) onOpen;  // after Rust opened it (a row, or New conversation)
  final void Function(String? id)? onRequest;
  final VoidCallback? onRequestFailed;
}
/// The long-press sheet of a conversation row: Rename, Pin/Unpin (was `_actions`).
Future<void> conversationActions(BuildContext context, Gateway gateway, UiConversationMeta row);
```

  The `NavigationDrawer`'s `children` are:
  - the header;
  - four `NavigationDrawerDestination`s;
  - a `Divider`;
  - **New conversation** (`FilledButton.tonalIcon`);
  - the `SearchBar`;
  - one `ListTile` per conversation row: pinned first; title in `ConversationTitle`; `relativeTime` subtitle; long press runs `conversationActions`.

  They are direct children, so the drawer's list builds them lazily. After a destination or an open, the drawer pops itself.

  The shell's `Scaffold` has:
  - `appBar: AppBar(leading: Badge(isLabelVisible: approvals > 0, label: Text('$approvals'), child: const DrawerButton()), title: …)`;
  - `drawer: ShellDrawer(…)`;
  - no `bottomNavigationBar`;
  - the composer as today, on every tab but Settings.

  `PopScope(canPop: tab == ShellTab.home)` makes Back from another tab go to Home. An open drawer takes Back first (its local history entry). The routes `inbox`, `chat:<id>` and `export:` keep their behaviour, and the first two also close an open drawer (`Navigator.popUntil(isFirst)` already does).

- [ ] **Step 1: Write the failing tests** in `shell_test.dart`, with a helper `openDrawer(tester)` that taps `find.byTooltip('Open navigation menu')`:
  - `drawer_has_destinations_and_conversations`: `Home`, `Inbox`, `Chat`, `Settings`, `New conversation` and the rows `Trip **plans**` and `Groceries` (each title inside an `AgentContentFrame`). There is no `NavigationBar`.
  - `hamburger_badge_counts_approvals` (replaces `inbox_badge_counts_approvals`): with two approvals, `2` shows on the `DrawerButton`'s `Badge`, and again on the Inbox destination once the drawer is open.
  - `inbox_route_selects_inbox`: the AppBar title is `Inbox`, and after `openDrawer` the `NavigationDrawer.selectedIndex` is 1.
  - `inbox_route_closes_drawer`: the drawer is open, then the route `inbox` arrives. The drawer is closed (`find.byType(NavigationDrawer)` finds nothing) and the title is `Inbox`.
  - `drawer_row_opens_conversation` (replaces `chat_list_and_back`): tap `Groceries`. `calls` contains `openConversation(2)`, the drawer closes, and the title shows `Groceries` in an `AgentContentFrame`.
  - `back_returns_home_then_leaves` (replaces `back_in_conversation_returns_to_list`): on Chat, `handlePopRoute()` is `true` and the title becomes `Home`; a second one is `false`.
  - `back_closes_drawer_first`: with the drawer open on Chat, `handlePopRoute()` closes it, and the title is still the conversation's.
  - `chat_route_opens_conversation` and `settings_has_no_composer`: adapted to the drawer.
  - In `conversation_list_test.dart`, each test pumps `PidroidApp` and opens the drawer. `new_conversation_opens_it` taps the drawer's **New conversation**.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/shell_test.dart test/conversation_list_test.dart test/composer_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement**, as in Interfaces.
- [ ] **Step 4: Verify.** Run `cd ui && flutter analyze && flutter test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/shell.dart ui/lib/shell_drawer.dart ui/lib/conversation/conversation_list_page.dart ui/lib/conversation/conversation_page.dart ui/test/shell_test.dart ui/test/conversation_list_test.dart ui/test/composer_test.dart && git commit -m "feat(ui): navigation drawer with the conversation list instead of the bottom bar"`.

### Task 8: The stats line and the model picker

**Files:**
- Create: `ui/lib/conversation/model_picker.dart`
- Modify: `ui/lib/conversation/conversation_page.dart` (`ChatStatsLine` above the list), `ui/lib/gateway/{gateway,rust_gateway}.dart`, `ui/test/fake_gateway.dart`
- Test: `ui/test/model_picker_test.dart` (new)

**Interfaces:**
- Consumes: Task 5 (`models`, `configure_conversation`) and Task 6 (`UiLive.agent`).
- Produces:

```dart
// Gateway (FakeGateway records `models` and `configureConversation(<id>, <model>, <level>)`; `modelsResult` sets its answer):
Future<List<UiModel>> models();
Future<void> configureConversation(String id, {required String modelId, required String thinkingLevel});
// model_picker.dart:
String formatTokens(int n);
/// One line: `<model name> · thinking <level> · <used> / <window>` (Copy), ellipsized; tapping it opens [showModelPicker]. Nothing when [agent] is null.
class ChatStatsLine extends StatelessWidget { const ChatStatsLine({super.key, required this.agent, required this.onTap}); final UiChatAgent? agent; final VoidCallback onTap; }
/// The sheet: the models (radio list, the current one checked), then `Thinking` (a `ChoiceChip` per level of the selected
/// model). Picking a model sends it with the current level when the model supports it, else its first level; picking a level sends it.
/// A refusal shows its `UiError.message` in a snackbar.
Future<void> showModelPicker(BuildContext context, Gateway gateway, String conversationId, UiChatAgent current);
```

  The line is PiDroid chrome showing runtime-reported text, so it uses plain `Text` with one line (`maxLines: 1`, ellipsis).

- [ ] **Step 1: Write the failing tests** in `model_picker_test.dart`:
  - `format_tokens`: 999 → `999`, 1000 → `1k`, 12345 → `12.3k`, 1000000 → `1M`, 1500000 → `1.5M`.
  - `stats_line_shows_model_thinking_context`: `live(agent: Claude Haiku 5.5, off, 12345, 1000000)` shows `Claude Haiku 5.5 · thinking off · 12.3k / 1M`.
  - `stats_line_unknown_usage`: no `contextTokens` shows `… · – / 1M`.
  - `stats_line_one_line`: a 300-character name is rendered by one `Text` with `maxLines == 1`.
  - `picker_lists_models_and_levels`:
    - tap the line, and the sheet lists `Claude Haiku 5.5` and `Claude Sonnet 5.5`;
    - tap Sonnet: `calls` contains `configureConversation(1, claude-sonnet-5-5, low)` (`off` is not one of Sonnet's levels);
    - the chips are now Sonnet's (no `off`); tap `high`: `configureConversation(1, claude-sonnet-5-5, high)`.
  - `picker_refusal_shows_message`: the fake throws `UiError(code: 'invalid', message: 'unknown model x')`, and the snackbar shows it.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/model_picker_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement.** Put `ChatStatsLine(agent: _live.agent, onTap: …)` at the top of the conversation page (outside `AgentContentFrame`, like the title).
- [ ] **Step 4: Verify.** Run `cd ui && flutter analyze && flutter test`. Expected: PASS.
- [ ] **Step 5: Commit.** Commit the files by path, with `-m "feat(ui): model and thinking picker from the chat, with a stats line"`.

### Task 9: Emulator journeys for the batch

**Files:**
- Modify: `ui/integration_test/app_test.dart`, `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt` (`REDIRECTS`), `docs/testing/user-journeys.md`
- Check, no change expected: `scripts/emulator-selftest.sh`. No drive names a bar label (`grep -n "tap Chat\|tap Inbox\|tap Home\|tap Settings"` finds nothing), and its test count comes from the test's `expected=`.

**Interfaces:**
- Produces (app_test.dart):

```dart
/// Opens the drawer (tooltip `Open navigation menu`) and taps [destination] (`Home`, `Inbox`, `Chat`, `Settings`) in it.
Future<void> goTo(WidgetTester tester, String destination);
// openNewConversation: the drawer's `New conversation`; every `tap(find.text('Chat'|'Inbox'|'Home'|'Settings'))`
// becomes `goTo`; the NavigationBar badge finders (L787, L1041–1047) read the DrawerButton's Badge.
```

- MockServer: `REDIRECTS = mapOf("moved.html" to "/page/article.html")`, served as `HTTP/1.1 302 Found` with that `Location` and `Content-Length: 0`.

- [ ] **Step 1: Write the journeys.**
  - Adapt the existing tests:
    - `web_fetch_html`: `answerCard(…, 'Allow this page')`;
    - `answerCard` finds `Allow this page` and `Allow this site` as `FilledButton`.
  - New tests, in this order after `web_fetch_html`:
    - `request_grant_then_fetch` (J23): `callTool('request_grant', {capability: {kind: net, origin: http://page.test, url: http://page.test/page/article.html}, reason: 'read the notes'})`, then the card's `Allow this page` (1 hour is the default). The answer is `Tool result: The user answered. Retry the original call. If they allowed only that page, other URLs still need approval.` (final fix #4) The row shows `Permission request` and no `{"kind"`. Then `callTool('web_fetch', {url: …/article.html})`: the answer contains `heron`, and no `ApprovalCard` showed meanwhile.
    - `web_site_grant_and_redirect` (J8b): `web_fetch` `http://page.test/page/moved.html` gives a card. Pick `1 hour`, then `Allow this site`. The answer contains `heron`: the redirect was followed with no second card.
    - `surface_checkbox_toggles` (J10b): `callTool('render_ui', {ui: '<a2ui>\nsurface("list")\nroot = Column([CheckBox("Milk", $/milk)])\n$/milk = false\n</a2ui>'})`. Tap `Milk`, and the `Checkbox` is `true`. Send `hello` and wait for `Hello there.`: it is still `true`.
    - `drawer_navigation` (J21): `goTo` each destination; the AppBar title matches. The drawer lists the conversations made so far, and opening one shows its entries.
    - `model_picker_reaches_model` (J22): tap the stats line; pick `Claude Sonnet 5.5`, then `high`. The line reads `Claude Sonnet 5.5 · thinking high`. `pidroid-probe:claude-sonnet-5-5` answers `Probe found`, and so does `pidroid-probe:"effort":"high"`. After that answer, the line ends `/ 1M`.
  - `docs/testing/user-journeys.md`:
    - J1, J5, J8 and J14 are rewritten for the drawer and the page/site card;
    - J10 gains its checkbox step;
    - add J21 Drawer navigation, J22 Model picker and stats, J23 Permission request, then fetch (each with Preconditions, Steps, Expected, Crosses);
    - Coverage table rows for them;
    - a "Last runs" line once Step 2 has run.
- [ ] **Step 2: Run on the emulator.** Run `scripts/emulator-selftest.sh ui` (runcloud CLI, API 36; CLAUDE.md). Expected: `SELFTEST DONE passed=<n> failed=0 expected=<n>`, with the new tests listed `PASS`. Record the date and counts in the journeys file.
- [ ] **Step 3: Commit.** `git add ui/integration_test/app_test.dart ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt docs/testing/user-journeys.md && git commit -m "test(emulator): journeys for the drawer, the model picker, page/site approvals and inline checklists"`.

---

## Owner questions

**Answered by the owner on 2026-12-01 (binding; these override the task text where they differ):**
1. **New conversations start from a fixed default set in Settings** (not the shown conversation's choice). Settings
   gets "Default model" and "Default thinking level"; stored in Rust (policy.db, bump its schema version, no
   migration); `createConversation` uses the stored default; the chat picker changes only the current conversation.
   Replace Task 5's `new_conversation_inherits_shown_choice` with `new_conversation_uses_settings_default`, and add the
   Settings rows to Task 8 (or Task 5's UI part) with a widget test.
2. Literal-valued inputs: the catalog note only (as recommended).
3. **Notifications get "Allow site once" too** (Kotlin `ApprovalNotifier`/`ApprovalReceiver`, the JNI scope string,
   one more button that needs unlock, like "Allow once"). Rust still decides; the action maps to
   `ApprovalAnswer::AllowSite`. Add a Kotlin/JNI test to Task 4 and a notification step to Task 9's journey.
4. Date range: today ± 100 years (as recommended).


1. **Which model does a new conversation start with?**
   - **Recommended:** the shown conversation's model and thinking level (Task 5 `createConversation`). It needs no new store, but after a switch a new chat follows whichever conversation was open.
   - Alternative: always the built-in default (`claude-haiku-5-5`, `off`), with no extra code; or a stored default in `policy.db`, which bumps its schema version (no migration).
2. **Literal-valued inputs (4b).**
   - **Recommended:** the catalog note only (Task 2, one line), which the a2ui skill's `guidelines.md` carries.
   - Alternatives:
     - `render_ui` could also append a hint naming the read-only inputs to its result (about 40 lines and a test);
     - a renderer override could make literal inputs locally editable, which departs from upstream's documented design.
3. **Notification approvals for web pages.**
   - **Recommended:** keep the notification's single "Allow once", which means this page, once. There is no change, and the site choice stays on the in-app card.
   - Alternative: add an "Allow site once" action (Kotlin `ApprovalNotifier`/`ApprovalReceiver`, the JNI scope string, one more button that needs unlock).
4. **Date range default (4c).**
   - **Recommended:** today ± 100 years when the agent gives no `min`/`max` (Task 2). A pick outside that range is clamped, and at text scale 2.0 the grid still opens about 40 years early (Flutter's bug).
   - Alternative: copy upstream's `DateTimeInput` (about 200 lines) to widen only the picker's range, or wait for the Flutter fix.

## Self-review

- **Coverage of the owner's items:**
  - 1: Tasks 5, 6, 8 and 9 (J22);
  - 2: Tasks 7 and 9 (J21);
  - 3: Tasks 3, 4 and 9 (J8b, J23), with the raw-JSON row in Task 4;
  - 4a: Task 1;
  - 4b: Tasks 1, 2 and 9 (J10b);
  - 4c: Task 2.
- **Upstream first:** configure, models, levels and clamping are upstream's. The custom parts are:
  - the stats sum: upstream does not export `estimateContext`;
  - the date-range wrapper and `findItemIndexCallback`, a Flutter API;
  - the site answer: the broker is PiDroid's own.
- **Names:**
  - `ApprovalAnswer::AllowSite`, `site_allowed`/`siteAllowed` and `answerApproval(…, site)` are used in Tasks 3, 4 and 9;
  - `UiChatAgent`/`UiLive.agent` in Tasks 6 and 8;
  - `UiModel`, `models` and `configureConversation`/`configure_conversation` in Tasks 5 and 8;
  - `ShellTab`/`ShellDrawer` in Tasks 7 and 9.
- **Stored formats:** unchanged, so no version bump is needed.
