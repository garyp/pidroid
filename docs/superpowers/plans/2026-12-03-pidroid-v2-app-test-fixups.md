# PiDroid v2 App-Test Fix-Ups (2026-12-03) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix what the owner found in the app test of 2026-12-03:

- a codemode admission error that tells the model what to do;
- tool rows that show the whole call and a readable result line;
- thinking that is requested and shown;
- surfaces that update in place, Home included;
- a shorter permission card;
- a "site and subdomains" web grant.

**Architecture:**

- **Codemode (item 1).** Only the text of `admission_timeout_message` changes, modelled on upstream's own admission text. The agent doc and the 2c plan follow.
- **Tool rows (item 2).**
  - `ui-feed.ts` drops the `_pidroid` stamp from the details it pushes. It still reads the stamp first, into `ext`/`ver`.
  - The Dart row, when expanded, shows the full name and every argument, following upstream's `formatToolCallWithArgs` with `expanded`.
  - The details block becomes one facts line built from the details' scalar fields. Raw JSON is no longer shown.
- **Thinking (item 3).**
  - The level already reaches the request: Durable passes `reasoning: thinkingLevel`, and pi-ai sends adaptive thinking with `display: "summarized"`. A test pins this.
  - The bug is that `ui-feed.ts` `joinText` drops `thinking` blocks.
  - The feed now carries each assistant entry's thinking, and the streaming partial's.
  - Rust adds a `Thinking` item before the entry's answer.
  - Flutter shows it collapsed, as pi-coding-agent's `AssistantMessageComponent` does. Redacted thinking shows as a note.
- **Surfaces (item 4).** This uses upstream's canvas model (`@a2ui/agent` README "Chat and canvas").
  - `render_ui` parses against a per-conversation `RendererState`, rebuilt from the conversation's earlier `render_ui` results. An Express block that targets an existing surface (`surface("id", update=true)`; as built, the earlier "no `root =`" rule was replaced by the explicit flag) compiles to `updateComponents`/`updateDataModel` for that surface.
  - Flutter folds every message for a surface into the row that created it, so the surface changes in place. `SurfaceView` applies appended messages without a reload.
  - The same messages go to Rust's new `SurfaceStore::apply_messages`, which updates the pinned Home copies of that conversation's surface.
  - `update_surface_data` is removed: one update path.
- **Card (item 5) and subdomains (item 6).**
  - **Rust** writes one short what-line (`web_fetch wants to open a page on www.google.com`) and the detail fields (for `net`, the URL only).
  - **Card layout:** Deny, Allow page, Allow site and **Allow site and subdomains**, with one small duration choice for whichever Allow is tapped.
  - **The new grant** is `ApprovalAnswer::AllowSubdomains`. It mints `net:<scheme>://<registrable domain>[:port]` with a new `Target::Subdomains`. The registrable domain comes from the Public Suffix List (`psl` crate), never a public suffix.
  - **Lookup:** for a `net` request, `live_grants` also reads that one registrable capability. Egress already re-authorizes every hop, so a subdomain redirect needs no second card.

**Tech Stack:**

- Rust 1.97.0;
- runtime-js on Pi Durable, pi-ai, pi-codemode and chord 1.7.0, pinned (1.7.0 is the latest on npm, checked 2026-12-03);
- `@a2ui/agent` 0.3.0 and `@a2ui/web_core` 0.17.0, pinned (the latest, 2026-12-01; upgraded from 0.2.1 and 0.16.1 in Task 6b);
- Flutter 3.50.1 (latest stable, 2026-11-20), frb 2.13.0 (latest);
- `a2ui_flutter` 0.6.0 and `a2ui_core` 0.10.0, pinned (the latest, 2026-12-01; upgraded from 0.5.0 and 0.9.0 in Task 6b).

**One new dependency:** `psl = "=2.1.270"`. See Task 5 and "Dependency".

**Spec and inputs:**
- [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md):
  - §7.3: approvals, the Approval UI, network egress;
  - §7.4: surfaces and Home;
  - §7.6: conversation rendering, tool rows, the trusted-UI rules;
  - §7.8: codemode limits.
- The owner's app test of 2026-12-03, items 1–6. The owner decisions given with this plan's request are binding:
  - the agent updates any surface in place;
  - the details block hides PiDroid internals and shows a readable facts line;
  - the card layout;
  - exact-site grants stay, plus a PSL-based subdomain grant;
  - notification actions stay.
- The [UX batch](2026-12-01-pidroid-v2-ux-batch.md), its [rulings](2026-12-02-pidroid-v2-ux-batch-rulings.md), the [phase 2c plan](2026-12-02-pidroid-v2-phase2c-codemode.md) and `CLAUDE.md`.

## Upstream cross-check (2026-12-03)

Versions were checked with `npm view`, the pub.dev API and the crates.io API. pi-coding-agent 1.7.0 was unpacked with `npm pack`, and `@a2ui/agent` 0.3.0, `@a2ui/web_core` 0.17.0, `a2ui_core` 0.10.0, `a2ui_flutter` 0.6.0 and `psl` 2.1.270 into the session scratchpad. None of these were committed.

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Codemode admission | pi-coding-agent 1.7.0 `dist/extensions/codemode/execute.js` L522; `docs/codemode.md` "Limits" L239 | Upstream says: "No codemode worker became free within 60 seconds. All 2 workers … are held by other scripts. Retry after they finish." PiDroid's slots can be held for days by scripts waiting on cards, so "retry" is the wrong advice here. | 1 |
| Tool call args, expanded | pi-coding-agent 1.7.0 `dist/core/tools/render-utils.js` L76–90 `formatToolCallWithArgs` | Collapsed: one line. Expanded: the title, then one `key: value` line per argument (a string as is, otherwise JSON indented by 2). | 2 |
| Result details | `runtime-js/src/builtins/install.ts` L26–33 `stampDetails`; `stamp/index.ts`; `ui-feed.ts` L188–197 `stampOf`; pi-durable 1.7.0 `dist/tools/read.js` L211–222 (`details.truncation`) | `_pidroid {ext, ver}` is PiDroid's own stamp. `stampOf` reads it into `ext`/`ver`, but the details keep it. Upstream `read` details hold only `truncation`. | 2 |
| Thinking request | pi-durable 1.7.0 `dist/harness/generation.js` L128, L153 (`reasoning: thinkingLevel` unless `off`); pi-ai 1.7.0 `dist/api/anthropic-messages.js` L839–873 (`streamSimple`: `reasoning` → `thinkingEnabled`, `effort`), L1077–1110 (`thinking: {type: "adaptive", display: options.thinkingDisplay ?? "summarized"}`; effort markers for `supportsMidConvoEffort` models) | The level reaches the request upstream, and summarized thinking is asked for. PiDroid's existing `configure_reaches_next_request` asserts `"effort":"high"`. | 3 |
| Thinking response | `anthropic-messages.js` L624–641 (a `thinking` block; `redacted_thinking` becomes `{type: "thinking", thinking: "[Reasoning redacted]", redacted: true}`), L672–678 (deltas) | Thinking is stored in the assistant message's `content`. `ui-feed.ts` `joinText` (L203–209) maps every non-text block to `""`, so the feed never shows it. **Root cause of item 3.** | 3 |
| Thinking display | pi-coding-agent 1.7.0 `dist/modes/interactive/components/assistant-message.js` L119–153 | A run of consecutive thinking blocks is trimmed, joined with `"\n\n"` and shown as Markdown in the thinking color. Collapsed, it shows the label `Thinking...`; a tap toggles it. | 3 |
| A2UI canvas updates | `@a2ui/agent` 0.2.1 README "Chat and canvas" L42–60 (one `RendererState` per conversation, passed to `parseResponse`); `src/utils/renderer-state.js` L95 (`RendererState`), L256 (`apply`); CHANGELOG 0.1.0 (an Express scope that does not create a surface emits `updateComponents` and one `updateDataModel` per assigned path); `src/inference-formats/express/prompt-generator.js` L362–388 (rules 10, 12 and 15: data paths, `deleteSurface`, `surface(id)`) | This is upstream's model for updating earlier surfaces. `compile.ts` L50–51 binds no state today, so an update to an earlier surface is rejected. | 4 |
| A2UI messages | `@a2ui/web_core` 0.16.1 `src/processing/message-processor.js` L843 (`createSurface` of an existing id throws "already exists"), L1270–1314 (`updateComponents` upserts by id; `updateDataModel` sets `path` or `/`, `value` absent removes); `a2ui_core` 0.9.0 `lib/src/processing/processor.dart` L450 (`processMessagesWithErrors` on a live processor), L1130 | An update is applied to the existing surface model. A second `processMessagesWithErrors` on the same processor applies only the new messages. | 4 |
| PSL crate | crates.io 2026-12-03: `psl` 2.1.270 (2026-12-02, 10.5 M recent downloads, MIT/Apache-2.0, `no_std`, list compiled in, released with each list update); `publicsuffix` 2.3.0 (2024-11-14, loads a list at run time) | **`psl`**: maintained, current list, no list file to ship. API: `psl::domain(bytes) -> Option<Domain>`, `psl::suffix` (`src/lib.rs`); `Suffix::is_known()`, `Type::{Icann, Private}` (psl-types 2.0.11 L79, L148). The private section is included: `data/rules.txt` L2862 `github.io`, L8033 `co.uk`, L176 `arpa`. | 5 |

**What upstream has no equivalent for, so PiDroid builds it:**
- the pinned-surface store update (Home is PiDroid's);
- the facts line;
- the card's what-line;
- the subdomain grant (upstream has no capability model).

## Root causes (found while writing this plan)

- **Item 2, cut name and arguments.** In `tool_row.dart` L117–140, the name and the summary are `maxLines: 1` with an ellipsis, collapsed or expanded. The expanded part adds only the output and `SelectableText(details)`, the raw JSON. That JSON holds `_pidroid` because `ui-feed.ts` L322 passes `m.details` through unchanged after `stampOf`.
- **Item 3, no thinking.** The feed drops thinking blocks (table above). The request side is correct. Task 3's first test asserts it, so a later regression fails.
- **Item 4, Home not updated.**
  - The model's only way to reach a pinned surface is `update_surface_data`. Its description and the a2ui `SKILL.md` (`skill.ts` L29) say that it refreshes *pinned* surfaces, and that `render_ui` "replaces" a surface.
  - The model cannot tell a surface is pinned. The `<ui_action>` turn from Home (`a2ui/index.ts` L93–120) carries the A2UI action, with no mark that it came from Home.
  - So the model redraws with `render_ui`, as the owner saw, and `render_ui` never touches `surfaces.db`.
  - Home itself re-renders on a store change: `SurfaceStore::changes` → `home()` → `SurfaceView.didUpdateWidget` compares `surface` (`surface_view.dart` L162–170). Task 4 Step 1 pins this with `home_tile_rerenders_on_data_change`, so a failure there would be a second cause to fix in the same task.
- **Item 5, repetition.**
  - `approval_card.dart` L121–145 prints `Tool: <tool>`, the capability `net:<origin>`, then every `card_fields` row (`origin`, `method`, `url`; `capability.rs` L561–567), then `description`.
  - The description is the schema template `Make a {method} request to {url}` (`schema/capabilities.schema.json` L38).
  - So the domain shows four times and the URL twice.

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2c and the UX batch apply unchanged**, among them:
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests (`test-key` against loopback mocks);
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - frb API without data enums or `u64`;
  - trusted UI rules: Rust text only on cards, agent text inside `AgentContentFrame`;
  - commits by explicit path, never `git add -A` (P23), only on branch `claude/fervent-cannon-lvas0s`;
  - `scripts/test.sh` before each commit.
- **Rust is the only security boundary.** Every grant is minted by `Broker::answer` from a Rust-built card. A subdomain grant is offered and minted only when Rust computes its domain. JS never names a domain.
- **One approval path.** The in-chat card, the notification, the Inbox list, delivery at boot and cancel-on-end are unchanged. **Notification actions are unchanged** (owner): no subdomain action is added to the notification, and its text stays `description`.
- **No migration code** (CLAUDE.md).
  - **`policy.db` keeps `VERSION` 6.** The new grant is a row in the existing `grants` table with a new `target_json` kind, `subdomains`. Every stored row stays readable, and no column or meaning changes. This is the same reasoning as UX ruling Q8.
  - **`surfaces.db` keeps version 2.** `apply_messages` writes the existing `components`/`data` columns.
  - If a task finds it must change either schema, it bumps that version, which refuses older data with a "delete the data directory" error, and records why in its commit.
- **Upstream first.** Use `RendererState` and the Express update scopes, pi-ai's thinking blocks, upstream's expanded-args layout and the `psl` crate, and cite them.
- **Keep it simple.** No new settings, no new notification actions, no per-extension grants.

### Caps and values

| What | Value |
|---|---|
| Codemode admission | unchanged: 2 slots, 60 s wait |
| Thinking text per entry | `MAX_UI_TEXT` (256 KiB), cut by `Cut.text`, counted in `truncatedBytes` |
| Facts line | the details' top-level scalars plus the scalars of top-level objects (one level). Keys starting with `_` are skipped. `false` is skipped; `true` shows the key alone. A value already shown is skipped. Each value is cut to 80 characters. At most 2 lines, with an ellipsis. |
| `render_ui` history (`RENDER_HISTORY_ENTRIES`, `RENDER_HISTORY_BYTES`) | the newest 1,000 entries (Rust's `MAX_HELD`), and at most 128 KiB of earlier `details.messages`, newest first (the emulator's `render_history` probe, run.cloud API 36, 2026-12-03: the rebuild took 943 ms for 2 dense renders, 129,516 bytes, and 1,881 ms for 4 renders, 259,032 bytes, past the 1 s bound; P9). A surface older than that is unknown, and an update to it fails with upstream's error. |
| `surface_apply` input (`MAX_APPLY_BYTES`) | 64 KiB of messages JSON (`MAX_UI_JSON`); each pin stays within `MAX_SURFACE_BYTES` (256 KiB), all or nothing per call |
| Subdomain grant | offered only when all of these hold:<ul><li>a `GET` page card, not `local_network`, not pinned to a LAN device;</li><li>the URL host is a DNS name (not an IP literal);</li><li>`psl::suffix` `is_known()`;</li><li>the suffix is not `arpa` or under it;</li><li>`psl::domain` gives a registrable domain.</li></ul>It covers that domain and every host ending `.<domain>`, with the **same scheme and the same port** as the card's URL (an explicit port must match; a default port matches only the default). |
| Card duration default | `1 hour` on cards that offer site options; otherwise today's (`Once` when allowed, else `1 hour`); `Once` fixed on local-network cards (see Owner decisions, D1) |

### Copy (exact)

| Where | Text |
|---|---|
| Codemode admission (`admission_timeout_message`) | `No codemode worker became free within <n> s. Every worker is held by another script, often one waiting for the user to answer an approval card. Do not retry now: wait until the user has answered, or ask the user to answer the pending approvals. You can still call tools directly.` |
| `codemode.md` "Limits", after the "At most two" line | `- A script waiting for the user's answer on an approval card keeps its slot. If every slot is held that way, a new script fails with "No codemode worker became free": do not retry it; wait for the user's answers or ask the user to answer the pending approvals, and call tools directly meanwhile.` |
| Thinking row header | `Thinking` (done), `Thinking…` (streaming); expand tooltip `Show thinking` / `Hide thinking` |
| Redacted note | `Some reasoning was redacted by the provider.` |
| `render_ui` description | `Show UI, or update a surface shown earlier in this conversation. Read the a2ui skill (/resources/skills/a2ui/SKILL.md) before the first call.` |
| `SKILL.md`, replacing the paragraph "Each render_ui call must create … update_surface_data." | `A render_ui block can create surfaces and update surfaces that earlier render_ui calls in this conversation created. To change a surface, target it with surface("<id>", update=true) and write only what changes: $/path = value for data, or the components to redefine. The surface changes where it is, in the conversation and on Home if the user pinned it; do not draw it again. To replace a surface entirely, deleteSurface("<id>") first, then create it.` |
| `SKILL.md`, the `<ui_error>` sentence of the "When the user acts on a surface" paragraph | `A surface that fails to render sends its error the same way, as <ui_error>…</ui_error>; fix the surface with an update in place (surface("<id>", update=true)), or deleteSurface("<id>") and create it again.` |
| `render_ui` result text | `Shown: <created ids>.`, `Updated in place: <updated ids>.` and `Removed: <deleted ids>.`, each only when it has ids (in that order, joined by a space; `Shown: .` when the block created, updated and deleted nothing), then ` Pinned copies on Home updated: <n>.` when `n` > 0, or ` Home copies not updated: <Rust error>.` on a refusal (`renderText`, `a2ui/index.ts`) |
| Update-only row in the chat | `Updated "<id>" above` (in the agent box); a created surface a later call deleted and created again keeps `Replaced below` |
| Card what-line, `net` `GET` | `<tool> wants to open a page on <host>` |
| … other method | `<tool> wants to send a <METHOD> request to <host>` |
| … local network or pinned hop | `<tool> wants to open a page on a device on your local network: <host>` (other methods: `… send a <METHOD> request to a device on your local network: <host>`) |
| … `net` without a URL | `<tool> wants to connect to <origin>` |
| … other kinds | `<tool> wants to <description with its first letter lowercased>` (e.g. `write wants to write files at /files/notes.md`) |
| `<host>` | the URL's host, then `:<port>` when the port is explicit; bold on the card |
| Card detail | `net` with a URL: the full URL, once, monospace, no label. `device`: its `card_fields` minus `op`, labelled as today. Every other kind: none. |
| Card buttons, page card | `Deny`, `Allow page`, `Allow site`, `Allow site and subdomains` (the last only with `domain`) |
| Card buttons, local-network | `Deny`, `Allow once` (unchanged) |
| Card buttons, other | `Deny`, `Allow` (unchanged) |
| Duration choice | segments `Once` (when allowed), `1 hour`, `Always`; small (`VisualDensity.compact`); hidden on local-network cards |
| Site hint (page card) | `Site options allow any request, not just this page.`; with `domain`, then: ` "And subdomains" covers all of <domain>.` |
| Grant row (Settings → Permissions) | `<domain> and its subdomains` |
| `web_fetch` description, replacing "they may allow that page or the whole site." | `they may allow that page, the whole site, or the site and its subdomains.` |

## Review Focus

1. **A subdomain grant never reaches past the registrable domain.** A grant made on `alice.github.io` does not cover `bob.github.io`, and none is offered for `github.io` or `co.uk` themselves. *Task 5: `subdomain_grant_never_covers_public_suffix`.*
2. **A subdomain grant meets another scheme, port or domain on a redirect.**
   - `https://duckduckgo.com` → `http://html.duckduckgo.com`, or to `:8443`, or to `duckduckgo.net`: the hop still asks on its own card, and nothing is sent before the answer.
   - A deny grant still wins over a subdomain allow.
   - *Task 5: `subdomain_grant_scheme_and_port_must_match`, `subdomain_redirect_other_domain_asks`.*
3. **The user is typing in an inline surface when the agent updates it.** The update applies in place, and the typed text and ticks stay, unless the update writes that path. *Task 4: `appended_update_keeps_user_input`.*
4. **An update to a surface whose creating call is not loaded** (older than "Load earlier"), or older than the history bound. The chat row shows `Updated "<id>" above` and crashes nothing. If the agent's state no longer knows the surface, the result is upstream's error, and the model can create it again. *Task 4: `update_without_loaded_creator_shows_line`; JS `render_history_bound`.*
5. **A huge or hostile thinking block** (U+202E, 1 MB, lone surrogates): it is capped, well-formed, shown as Markdown inside the agent box, and collapsed. *Task 3: `thinking_capped_and_well_formed`, `thinking_row_collapsed_by_default`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `core/pidroid-core/src/codemode.rs` | `admission_timeout_message` text; its test | 1 |
| `runtime-js/agent-docs/docs/codemode.md` | "Limits" line | 1 |
| `docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md` | "Caps and values" admission text; drop the Known gap "Two scripts waiting on cards can hold both VM slots" | 1 |
| `runtime-js/src/ui-feed.ts` | details without `_pidroid` (2); `thinking`, `thinkingRedacted`, live `thinking` (3) | 2, 3 |
| `ui/lib/conversation/tool_row.dart`, `overlay.dart` | full header and `argsLines` when expanded; `detailsFacts` line | 2 |
| `core/pidroid-core/src/ui/conversation.rs`, `ui/api/types.rs`, frb output | `FeedEntry::Assistant.thinking*`, `FeedLive.thinking`; `UiItemKind::Thinking`, `UiItem.redacted`, `UiLive.streaming_thinking` | 3 |
| `ui/lib/conversation/thinking_row.dart` (new), `conversation_page.dart` | `ThinkingRow` | 3 |
| `core/pidroid-core/tests/fixtures/anthropic_thinking.sse` (new) | thinking, redacted thinking, text | 3 |
| `runtime-js/src/builtins/a2ui/{index,compile,skill}.ts`, `src/harness-adapter.ts`, `src/approvals.ts`, `src/pidroid/{surface.ts,modules.d.ts}`, `agent-docs/docs/extensions.md` | canvas state, `updatedIds`, `apply`, `update_surface_data` removed, docs | 4 |
| `core/pidroid-core/src/surfaces.rs`, `a2ui.rs`, `agent.rs`, `tests/fixtures/host_table.txt` | `apply_messages`, `remove_pointer`, host function `surface_apply` | 4 |
| `ui/lib/conversation/inline_surface.dart`, `conversation_page.dart`, `ui/lib/home/surface_view.dart` | `surfaceTracks`, in-place rows, appended messages | 4 |
| `core/Cargo.toml`, `core/pidroid-core/Cargo.toml`, `core/Cargo.lock` | `psl = "=2.1.270"` | 5 |
| `core/pidroid-core/src/broker/{site.rs (new),grants.rs,approvals.rs,mod.rs}`, `ui/inbox.rs` | `subdomain_origin`, `Target::Subdomains`, `AllowSubdomains`, `PendingApproval.domain`, two-capability lookup, grant text | 5 |
| `core/pidroid-core/src/broker/capability.rs`, `broker/approvals.rs`, `ui/inbox.rs`, `ui/api/{approval,types}.rs`, frb output | `card_what`, `card_details`; `UiApproval.{what, what_host, domain}`; `UiReach` | 6 |
| `ui/lib/trusted/approval_card.dart`, `gateway/{gateway,rust_gateway}.dart`, `conversation_page.dart`, `inbox/inbox_page.dart`, `shell.dart` | the card and `reach` | 6 |
| `runtime-js/src/builtins/web-fetch/index.ts`, `request-grant/index.ts` | description copy | 6 |
| `ui/integration_test/app_test.dart`, `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`, `core/pidroid-core/src/jni/mod.rs` (debug rewrites), `docs/testing/user-journeys.md` | journeys | 7 |

`ui/lib/src/rust/*` and `core/pidroid-core/src/frb_generated.rs` are regenerated with `flutter_rust_bridge_codegen generate` in each task that changes `crate::ui::api`: Tasks 3, 6, and 5 if its `PendingApproval` change reaches the API. Tasks run in order. Tasks 2 and 3 both touch `ui-feed.ts`, and Tasks 3, 4 and 6 all touch `conversation_page.dart`, so none runs in parallel with another.

---

### Task 1: The codemode admission error tells the model to wait or ask

**Files:**
- Modify: `core/pidroid-core/src/codemode.rs` (`admission_timeout_message` ~L837; test `admission_times_out_after_60s` ~L1591), `runtime-js/agent-docs/docs/codemode.md` ("Limits" L230–237), `docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md` (Caps row "Concurrent VMs" L212; the Known-gaps bullet "Two scripts waiting on cards can hold both VM slots" ~L984)
- Test: the same module test; `runtime-js/test/agent-docs.test.mjs` (unchanged, must still pass)

**Interfaces:** `pub fn admission_timeout_message(wait: Duration) -> String` keeps its signature (used only by the serve loop of 2c Task 2).

- [ ] **Step 1: Write the failing test.** In `admission_times_out_after_60s`, assert the batch is `[failure("sandbox", <the Copy text with n = 60>)]`. Add `admission_text_says_wait_or_ask`: the text contains `waiting for the user to answer an approval card` and `Do not retry`, and does not contain `Retry after`.
- [ ] **Step 2: Run, expect FAIL.** `cd core && cargo test -p pidroid-core codemode::tests::admission`
- [ ] **Step 3: Implement.** Change the format string to the Copy text, add the `codemode.md` line, update the 2c plan's Caps row text, and delete that Known-gaps bullet.
- [ ] **Step 4: Run, expect PASS.** Step 2's command, plus `cd runtime-js && npm test -- --test-name-pattern agent-docs`.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/codemode.rs runtime-js/agent-docs/docs/codemode.md docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md && git commit -m "fix(codemode): admission error tells the model to wait for or ask the user, not retry"`

### Task 2: Tool rows show the whole call and a readable facts line

**Files:**
- Modify: `runtime-js/src/ui-feed.ts` (`stampOf` L191, `shapeEntry` L318–335, slot shaping L452–456), `ui/lib/conversation/tool_row.dart`, `ui/lib/conversation/overlay.dart`
- Test: `runtime-js/test/ui-feed.test.mjs`, `ui/test/conversation_test.dart` (tool row group), `ui/test/overlay_test.dart`

**Interfaces:**
- Produces (ui-feed.ts): `function withoutStamp(details: unknown): unknown`. It returns `details` without `_pidroid`. An object left empty becomes `undefined`. It is applied after `stampOf`, before `cut.json`, for results and slots.
- Produces (overlay.dart):

```dart
/// One `key: value` line per top-level argument, as upstream `formatToolCallWithArgs` (expanded):
/// strings as they are, other values as JSON indented by 2; a non-object is one `args: <json>` line.
List<String> argsLines(String? argsJson);
/// The facts line (Caps and values), or null when the details hold none.
String? detailsFacts(String? detailsJson);
```

- [ ] **Step 1: Write the failing tests.**
  - JS `result_details_drop_stamp`: a `web_fetch` result with details `{status: 200, contentType: "text/html", bytes: 10, _pidroid: {ext: "web-fetch", ver: "1.0.0"}}` shapes to `details` without `_pidroid`, and with `ext: "web-fetch"`, `ver: "1.0.0"`. A result whose details are only the stamp has no `details`.
  - Dart `argsLines`: `{"path": "/resources/skills/a2ui/SKILL.md", "offset": 1}` gives `["path: /resources/skills/a2ui/SKILL.md", "offset: 1"]`. A nested object gives indented JSON lines.
  - Dart `detailsFacts`:
    - `{"status":200,"statusText":"200","url":"https://x.test/a","contentType":"text/html","bytes":5120,"truncated":false}` gives `status 200 · url https://x.test/a · content type text/html · bytes 5120`;
    - `{"truncation":{"truncated":true,"totalLines":900}}` gives `truncated · total lines 900`;
    - `{"_x":1}` gives `null`.
  - Dart widget `expanded_row_shows_full_name_and_args`: a done `read` item with a long path. Collapsed, the header is one line. After `Show output`:
    - the full path is found exactly (`find.text('path: /resources/skills/a2ui/SKILL.md')`);
    - `Read file` and the line `read` (the tool name, shown because the view renames it) are shown;
    - no `{"` and no `_pidroid` text is found;
    - the facts line is shown.
- [ ] **Step 2: Run, expect FAIL.** `cd runtime-js && npm test -- --test-name-pattern result_details_drop_stamp`; `cd ui && flutter test test/overlay_test.dart test/conversation_test.dart`
- [ ] **Step 3: Implement.**
  - `withoutStamp` in ui-feed.
  - In `ToolRow`:
    - when `_expanded`, the header `Text`s lose `maxLines`/ellipsis;
    - under the header comes a `SelectableText` (monospace) of the tool `name` when a view renames it, then `argsLines(tool?.argsJson)`;
    - `canExpand` also when there are arguments;
    - the `Details` label and raw JSON are replaced by `detailsFacts(details)` as one `bodySmall` line, `maxLines: 2`.
  - The facts line humanizes keys (`contentType` becomes `content type`).
  - Everything stays inside the existing `AgentContentFrame`.
- [ ] **Step 4: Run, expect PASS.** Step 2's commands, then `scripts/test.sh`.
- [ ] **Step 5: Commit.** `git add runtime-js/src/ui-feed.ts runtime-js/test/ui-feed.test.mjs ui/lib/conversation/tool_row.dart ui/lib/conversation/overlay.dart ui/test/overlay_test.dart ui/test/conversation_test.dart && git commit -m "fix(ui): expanded tool rows show the full call; details become a facts line without PiDroid internals"`

### Task 3: Thinking reaches the request and shows, collapsed

**Files:**
- Modify: `runtime-js/src/ui-feed.ts` (`FeedEntry` assistant, `FeedLive`, `shapeEntry`, live L429–434), `core/pidroid-core/src/ui/conversation.rs` (`FeedEntry::Assistant` ~L95, `FeedLive`, item build ~L1006), `core/pidroid-core/src/ui/api/types.rs` (`UiItemKind`, `UiItem`, `UiLive`), frb output, `ui/lib/conversation/conversation_page.dart` (`_row`, streaming row)
- Create: `ui/lib/conversation/thinking_row.dart`, `core/pidroid-core/tests/fixtures/anthropic_thinking.sse`
- Test: `core/pidroid-core/tests/models.rs`, `core/pidroid-core/tests/ui_conversation.rs`, `runtime-js/test/ui-feed.test.mjs`, `ui/test/conversation_test.dart`

**Interfaces:**
- Produces (feed JSON → Rust):
  - assistant entries gain `thinking?: string` and `thinkingRedacted?: true`;
  - `FeedLive` gains `thinking?: string`, the streaming partial's.
  - Building them follows pi-coding-agent's `assistant-message.js` L119–141: the trimmed, non-empty, non-redacted `thinking` blocks, joined with `"\n\n"`, then `cut.text`. `thinkingRedacted` is set when any block has `redacted: true`.
- Produces (Rust):
  - `UiItemKind::Thinking`;
  - `UiItem.redacted: bool`, false for other kinds;
  - `UiLive.streaming_thinking: Option<String>`.
  - A thinking item, key `thinking:<entry id>`, precedes the entry's assistant item and tool items. It is emitted when `thinking` is non-empty or `thinkingRedacted` is set.
- Produces (Dart): `class ThinkingRow extends StatefulWidget { const ThinkingRow({super.key, required this.text, required this.redacted, this.streaming = false}); }`.

- [ ] **Step 1: Write the failing tests.**
  - `models.rs` `thinking_level_reaches_provider_request`:
    - configure `HAIKU` at `medium`, then submit;
    - the request body contains `"display":"summarized"` and `"effort":"medium"`;
    - at `off`, it contains `"thinking":{"type":"disabled"}` or no `"type":"adaptive"` (whichever pi-ai sends for that model; assert the one it does).
    - This passes today: it is the regression pin for "the level reaches the request". If it fails, the root cause is in `configure`/`agentChange`, and the task fixes it there.
  - `ui_conversation.rs`:
    - `thinking_item_before_answer`: an assistant `FeedEntry` with `thinking: "Plan: greet."`, `thinkingRedacted: true` and text `Hello there.` gives the items `[Thinking("Plan: greet.", redacted), Assistant("Hello there.")]`;
    - `thinking_capped_and_well_formed`: 1 MB of thinking with U+202E and lone surrogates. Rust re-checks `MAX_UI_TEXT` and counts the cut.
  - A desktop turn with `anthropic_thinking.sse`:
    - the fixture holds a `thinking` block (`Plan: greet.`), a `redacted_thinking` block and a text block (`Hello there.`);
    - add it as `thinking_shows_in_feed` in `turn.rs`: the conversation's items are as above.
  - JS `assistant_thinking_shaped`, `live_thinking_shaped`.
  - Dart:
    - `thinking_row_collapsed_by_default`: `Thinking` is shown, the text is not;
    - `thinking_row_expands`: tap, then the Markdown text shows inside an `AgentContentFrame`;
    - `redacted_thinking_note`: the Copy note;
    - `streaming_thinking_row`: `UiLive.streamingThinking` shows `Thinking…` above the streamed text.
- [ ] **Step 2: Run, expect FAIL** (except the models test). `cd core && cargo test -p pidroid-core --features test-hooks --test ui_conversation --test turn --test models`; `cd runtime-js && npm test`; `cd ui && flutter test test/conversation_test.dart`
- [ ] **Step 3: Implement.**
  - The feed fields, the Rust serde fields (`#[serde(default)]`; the struct keeps `deny_unknown_fields`), the item, and frb regenerated.
  - `ThinkingRow` header:
    - drawn as PiDroid chrome: a `psychology_outlined` icon, `Thinking`/`Thinking…`, and an expand `IconButton` with the Copy tooltip;
    - the body is `SafeMarkdown` of `text` in `AgentContentFrame(capped: false)`, styled italic and `onSurfaceVariant` as upstream's thinking color, then the redacted note.
  - `_row` maps `UiItemKind.thinking`. The streaming row shows a `ThinkingRow(streaming: true)` above the streamed text while `streamingThinking` is set.
- [ ] **Step 4: Run, expect PASS**, then `scripts/test.sh`.
- [ ] **Step 5: Commit.** `git add` the files above (including `core/pidroid-core/src/frb_generated.rs ui/lib/src/rust`) `&& git commit -m "feat(chat): show the model's thinking, collapsed; pin that the thinking level reaches the request"`

### Task 4: Surfaces update in place, in the chat and on Home

**Files:**
- Modify (JS): `runtime-js/src/builtins/a2ui/compile.ts` (`compileUi` takes a state; `updatedIds`), `a2ui/index.ts` (`render_ui` rebuilds the state, applies to pins, output text; `update_surface_data` removed; `latestRenderOf` counts `updatedIds`), `a2ui/skill.ts` (`SKILL_BODY` Copy), `src/harness-adapter.ts` (`renderHistory` setter at boot), `src/approvals.ts` (L84–85: `render_ui` declares `{kind: "surface"}` instead of `update_surface_data`), `src/pidroid/surface.ts` and `modules.d.ts` (`apply`), `agent-docs/docs/extensions.md` (L110, L120–126, L394)
- Modify (Rust): `core/pidroid-core/src/surfaces.rs` (`apply_messages`), `a2ui.rs` (`remove_pointer`), `agent.rs` (host function `surface_apply` next to `surface_update_fn` ~L3102), `tests/fixtures/host_table.txt`
- Modify (Dart): `ui/lib/conversation/inline_surface.dart` (`surfaceTracks` replaces `latestSurfaceCalls`), `conversation_page.dart` (`_Surfaces`), `ui/lib/home/surface_view.dart` (`didUpdateWidget` appends)
- Test: `runtime-js/test/a2ui.test.mjs`, `runtime-js/test/pidroid-modules.test.mjs`, `core/pidroid-core/tests/surfaces.rs`, `tests/render_ui.rs`, `tests/pidroid_surface.rs`, `ui/test/inline_surface_test.dart`, `ui/test/conversation_test.dart`, `ui/test/home_test.dart`

**Interfaces:**
- JS:

```ts
// compile.ts
export function compileUi(ui: string, state?: RendererState):
  { messages: AgentToRendererMessage[]; surfaceIds: string[]; updatedIds: string[] };
// a2ui/index.ts: the boot sets how a conversation's earlier render messages are read
// (harness-adapter: newest RENDER_HISTORY_ENTRIES entries, RENDER_HISTORY_BYTES, returned oldest first).
export function setRenderHistory(read: (conversationId: string, context: Context) => Promise<AgentToRendererMessage[][]>): void;
// pidroid:surface
export function apply(messages: unknown[], opts: { conversationId: string }, context?: Context): Promise<{ updated: number }>;
```

  - `render_ui` builds `processor.createState()` and runs `state.apply(messages)` for each earlier render, oldest first, skipping one that throws. It then compiles with that state.
  - Its details are `{messages, surfaceIds, updatedIds}`.
  - `updatedIds` holds the surfaces the call changed but did not create, in order.
  - When `updatedIds` is non-empty, or a created id may have a pin, it calls `apply(messages, {conversationId})`.
- Rust:

```rust
impl SurfaceStore {
    /// Applies A2UI v1.0 messages to the pins of `conversation_id` whose `surface_key` is the
    /// message's surfaceId, in order: `createSurface` resets that pin (components `[]`, data `{}`),
    /// `updateComponents` upserts components by `id`, `updateDataModel` sets `path` (default "/")
    /// or removes it when `value` is absent, `deleteSurface` leaves the pin. Each changed pin is
    /// re-checked (`validate_components`, `MAX_SURFACE_BYTES`); any failure changes nothing.
    /// Returns how many pins changed; ticks `changes` when > 0.
    pub fn apply_messages(&self, conversation_id: &str, messages: &[Value], now_ms: u64) -> Result<usize, SurfaceError>;
}
pub fn remove_pointer(data: &mut Value, pointer: &str) -> Result<(), String>; // a2ui.rs
// host function `surface_apply` {ext, call?, conversationId, messages} -> {updated}; `surface:write`
// authorized as `surface_update` is; input over MAX_APPLY_BYTES is `LimitExceeded`.
```

- Dart:

```dart
/// For each surfaceId: the item key of the call whose createSurface made the live surface, the
/// result id of the newest call that touched it (its renderer errors name it), and every message
/// about it from that call on, in order. A later createSurface starts a new track.
Map<String, ({String homeKey, String? renderId, List<Map<String, Object?>> messages})> surfaceTracks(UiConversation conv);
```

  - `renderUiCall` also returns `updatedIds`.
  - In `_Surfaces`, each id of `surfaceIds` shows an `InlineSurface` with the track's messages when `track.homeKey == itemKey`, and `Replaced below` otherwise. Each id of `updatedIds` shows `Updated "<id>" above`.
  - `SurfaceView.didUpdateWidget`: when the old `messages` are a prefix of the new ones (by `jsonEncode` of each), it runs `_processor.processMessagesWithErrors(tail)` with no reload. Any other change reloads, as today.

- [ ] **Step 1: Write the failing tests.** These are the root-cause checks first.
  - `home_test.dart` `home_tile_rerenders_on_data_change`: the fake gateway's `home()` emits a surface, then the same id with new `dataJson`. The tile shows the new text. Expected PASS. If it fails, Home is a second cause, and this task fixes `SurfaceView`'s comparison.
  - `surfaces.rs`:
    - `apply_messages_updates_pinned_data` (`updateDataModel` `/tasks/1`);
    - `apply_messages_upserts_components`;
    - `apply_messages_removes_absent_value`;
    - `apply_messages_scoped_to_conversation` (a pin from conversation `"3"` is untouched);
    - `apply_messages_create_resets_pin`;
    - `apply_messages_delete_keeps_pin`;
    - `apply_messages_all_or_nothing_over_cap` (one pin over `MAX_SURFACE_BYTES`: neither pin changes);
    - `apply_messages_refuses_bad_components`.
  - `a2ui.test.mjs`:
    - `update_scope_targets_earlier_surface`: compile `<a2ui>surface("tracker") root = Column([...]) $/tasks = [...]</a2ui>`, then, with the same state, `<a2ui>surface("tracker") $/tasks/1 = {"title":"Two","done":false}</a2ui>`. This gives one `updateDataModel` with `path: "/tasks/1"`, `surfaceIds: []` and `updatedIds: ["tracker"]`;
    - `update_without_state_rejected` (today's behaviour, upstream's message);
    - `create_existing_surface_rejected` (`already exists`);
    - `render_history_bound` (the 128 KiB cap drops the oldest renders).
  - `render_ui.rs` `render_ui_update_reaches_pin`, end to end:
    - the model renders `tracker`, the test pins it through `App::pin_surface`, then the model calls `render_ui` with the update scope;
    - `read_home` shows the new task;
    - the result text is `Updated in place: tracker. Pinned copies on Home updated: 1.`;
    - `update_surface_data` is not in the tool list.
  - Dart:
    - `update_applies_in_place`: a create call and an update call. One `InlineSurface`, at the first row, shows `Two`, and the second row shows `Updated "tracker" above`;
    - `appended_update_keeps_user_input`: type in a bound `TextField`, then an appended update to another path. The typed text stays;
    - `update_without_loaded_creator_shows_line`;
    - `recreated_surface_marks_old_replaced`.
- [ ] **Step 2: Run, expect FAIL.** `cd runtime-js && npm test`; `cd core && cargo test -p pidroid-core --features test-hooks --test surfaces --test render_ui --test pidroid_surface`; `cd ui && flutter test test/home_test.dart test/inline_surface_test.dart test/conversation_test.dart`
- [ ] **Step 3: Implement** as the Interfaces say.
  - Update the docs: the `SKILL.md` and `render_ui` Copy; `extensions.md`'s `pidroid:surface` row and example, which document `apply` beside `update`, and L394.
  - Remove `update_surface_data` with no compatibility path.
  - Keep `pidroid:surface` `update()`: it is the extension API.
- [ ] **Step 4: Run, expect PASS**, then `scripts/test.sh`.
- [ ] **Step 5: Commit.** `git add` the files above `&& git commit -m "feat(surfaces): render_ui updates any surface in place, in the chat and its pinned Home copies (A2UI canvas state)"`

### Task 5: "Site and subdomains" grants in the broker (PSL)

**Files:**
- Modify: `core/Cargo.toml` (`[workspace.dependencies] psl = "=2.1.270"`), `core/pidroid-core/Cargo.toml` (`psl = { workspace = true }`), `core/Cargo.lock`
- Create: `core/pidroid-core/src/broker/site.rs`
- Modify: `core/pidroid-core/src/broker/grants.rs` (`Target`, `covers`, `to_json`/`from_json`, `live_grants` L288–305, `decide` L316, `validate_spec`), `broker/approvals.rs` (`ApprovalAnswer`, `answer` L536–600, `pending` L620–660, `PendingApproval`), `broker/mod.rs` (`evaluate` L844–864, `covered_by` L809–828), `ui/inbox.rs` (grant text ~L260)
- Test: `core/pidroid-core/tests/broker.rs`, `core/pidroid-core/tests/web_fetch.rs`

**Interfaces:**

```rust
// broker/site.rs
/// The subdomain-grant origin for `url`: `<scheme>://<registrable domain>[:<explicit port>]`, or
/// None (not http(s), an IP literal, an unknown suffix (`psl::suffix(..).is_known()` false), a
/// suffix of `arpa` or under it, or no registrable domain, e.g. `github.io` itself).
pub fn subdomain_origin(url: &url::Url) -> Option<String>;
/// The registrable domain of a `net:` origin (for the card and the grant text).
pub fn domain_of(origin: &str) -> Option<String>;
// grants.rs
pub enum Target { Any, FsPrefix(String), Exact(Params), Origin(String),
    /// `net` only, on the capability `net:<scheme>://<domain>[:port]`: any request whose origin
    /// has that scheme and port and whose host is `<domain>` or ends with `.<domain>`.
    Subdomains }
impl Target { pub fn covers(&self, req: &CapabilityRequest, grant_capability: &Capability) -> bool; }
// target_json: {"kind":"subdomains"}
// approvals.rs
pub enum ApprovalAnswer { Allow(GrantScope), AllowSite(GrantScope),
    /// A page card with `domain`: mints `net:<subdomain_origin>` with `Target::Subdomains` in
    /// `scope` (`Once`: a lease on the call). `InvalidGrant` otherwise.
    AllowSubdomains(GrantScope), Deny(GrantScope) }
// PendingApproval: pub domain: Option<String>  // Some only when the card offers the option
```

- `live_grants` for a `net` request with `Params::Net` also reads the grants of `net:<subdomain_origin(url)>` when that origin differs from the request's. `decide` then applies the usual order: deny wins, then the most specific.
- `pending` sets `domain` only for `site_allowed && !local && !pinned` and `subdomain_origin(url)` is `Some`.

- [ ] **Step 1: Write the failing tests** (`broker.rs`).
  - `subdomain_origin_cases`:
    - `https://html.duckduckgo.com/x` → `https://duckduckgo.com`;
    - `https://news.bbc.co.uk` → `https://bbc.co.uk`;
    - `https://alice.github.io` → `https://alice.github.io`;
    - `https://example.com:8443/` → `https://example.com:8443`;
    - `None` for `https://github.io/`, `https://co.uk/`, `http://127.0.0.1/`, `http://[::1]/`, `http://192.168.1.2/`, `http://nas.local/`, `http://router.home.arpa/`, `http://page.test/`, `ftp://example.com/`.
  - `allow_subdomains_covers_registrable_domain`:
    - card for `GET https://duckduckgo.com/?q=a`, answered `AllowSubdomains(OneHour)`;
    - gate tasks for `https://html.duckduckgo.com/x`, `https://duckduckgo.com/y` and `https://a.b.duckduckgo.com/` are each `Allow`;
    - `admin().list()` holds one grant: `net:https://duckduckgo.com`, `Subdomains`, `1h`.
  - `subdomain_grant_never_covers_public_suffix`: granted on `https://alice.github.io/`, a request to `https://bob.github.io/` asks.
  - `subdomain_grant_scheme_and_port_must_match`: `http://www.duckduckgo.com/` and `https://www.duckduckgo.com:8443/` ask.
  - `deny_beats_subdomain_grant`: a capability-wide deny on `net:https://html.duckduckgo.com` still denies.
  - `allow_subdomains_once_is_lease`: `Once` covers the call's hops only, and another task asks.
  - `allow_subdomains_refused_without_domain`: on a POST card, a local-network card, a `page.test` card and an `fs` card, the result is `InvalidGrant` and the card stays pending.
  - `pending_marks_domain`: `domain` is `Some("duckduckgo.com")` for a duckduckgo GET card, and `None` for the cases above.
  - `subdomain_grant_text`: the Settings text is `duckduckgo.com and its subdomains`.
  - `web_fetch.rs` `subdomain_grant_covers_duckduckgo_redirect`. This is the owner's case, exactly:
    - origin rewrites send `https://duckduckgo.com` and `https://html.duckduckgo.com` to two scripted servers; `/` on the first answers `302` with `Location: https://html.duckduckgo.com/?q=heron`;
    - the model calls `web_fetch https://duckduckgo.com/?q=heron`, and the one card is answered `AllowSubdomains(Once)`;
    - exactly one card was filed;
    - the last result is `HTTP 200 https://html.duckduckgo.com/?q=heron (text/plain)` with the body;
    - both servers got one request;
    - there are no Inbox notices.
  - `site_grant_still_asks_for_subdomain_redirect`: the same with `AllowSite(Once)`. A second card is filed for `net:https://html.duckduckgo.com`.
  - `subdomain_redirect_other_domain_asks`: a redirect to `https://duckduckgo.net/` after `AllowSubdomains` parks on its own card, and that server gets nothing before the answer.
- [ ] **Step 2: Run, expect FAIL** (compile errors, then failures). `cd core && cargo test -p pidroid-core --features test-hooks --test broker --test web_fetch`
- [ ] **Step 3: Implement.**
  - Add `psl`. Implement `site.rs` over `psl::suffix`/`psl::domain` on the URL's ASCII (punycode) host, as `url::Url::host()` gives it (`Host::Domain`).
  - Add `Target::Subdomains`, the second capability in `live_grants`, and the answer and pending changes.
  - `validate_spec` refuses `Subdomains` on any capability other than `net` whose origin equals its own `subdomain_origin`, so Settings or a crafted spec cannot store `net:https://github.io` with `Subdomains`.
  - Audit: unchanged.
- [ ] **Step 4: Run, expect PASS**, plus `--test approvals --test egress --test open_url`, then `scripts/test.sh`.
- [ ] **Step 5: Commit.** `git add core/Cargo.toml core/Cargo.lock core/pidroid-core/Cargo.toml core/pidroid-core/src/broker core/pidroid-core/src/ui/inbox.rs core/pidroid-core/tests/broker.rs core/pidroid-core/tests/web_fetch.rs && git commit -m "feat(broker): allow a site and its subdomains, bounded by the Public Suffix List (psl 2.1.270)"`

### Task 6: The permission card: one what-line, the URL once, page/site/subdomain buttons, one duration

**Files:**
- Modify (Rust):
  - `core/pidroid-core/src/broker/capability.rs`: `card_what`, `card_details`;
  - `broker/approvals.rs`: `PendingApproval.what`, `what_host`, computed in `pending` (where `description` is);
  - `ui/inbox.rs` `approval_view`: `UiApproval` from those, `fields` from `card_details`, `capability` and `description` dropped;
  - `ui/api/types.rs`: `UiApproval`, `UiReach`;
  - `ui/api/approval.rs`: `answer_approval`;
  - frb output.
- Modify (Dart): `ui/lib/trusted/approval_card.dart`, `ui/lib/gateway/{gateway,rust_gateway}.dart`, `ui/lib/conversation/conversation_page.dart` (`_answer`), `ui/lib/inbox/inbox_page.dart`, `ui/lib/shell.dart` (L576, L601), `ui/test/fake_gateway.dart`
- Modify (JS copy): `runtime-js/src/builtins/web-fetch/index.ts` L206, `request-grant/index.ts` L68
- Test: `core/pidroid-core/src/broker/capability.rs` unit tests, `tests/approvals.rs`, `ui/test/approval_card_test.dart`, `ui/test/inbox_test.dart`, `ui/test/conversation_test.dart`

**Interfaces:**

```rust
/// The card's one line (Copy table), and the text in it to show bold (the host), if any.
pub fn card_what(tool: &str, req: &CapabilityRequest, local: bool) -> (String, Option<String>);
/// The card's detail fields: `net` with a URL → [("url", url)]; `device` → its fields minus `op`; else [].
pub fn card_details(req: &CapabilityRequest) -> Vec<(&'static str, String)>;
pub enum UiReach { Page, Site, SiteAndSubdomains }
// UiApproval: id, task_id, tool, what: String, what_host: Option<String>, fields (details),
//             agent_says, created_ms, once_allowed, site_allowed, local_network, domain: Option<String>
pub async fn answer_approval(id: String, allow: bool, scope: UiScope, reach: UiReach) -> Result<(), UiError>;
// allow && Site → AllowSite; allow && SiteAndSubdomains → AllowSubdomains; allow && Page → Allow; !allow → Deny.
```

```dart
// ApprovalCard.onAnswer:
final Future<void> Function(bool allow, UiScope scope, UiReach reach) onAnswer;
// Gateway.answerApproval(String id, {required bool allow, required UiScope scope, UiReach reach = UiReach.page})
```

- [ ] **Step 1: Write the failing tests.**
  - Rust `card_what_lines`: each Copy row, e.g.
    - (`web_fetch`, GET `https://www.google.com/search?q=x`) → `web_fetch wants to open a page on www.google.com`, bold `www.google.com`;
    - POST → `… send a POST request to …`;
    - local → `… a device on your local network: 192.168.1.5`;
    - `fs` write → `write wants to write files at /files/notes.md`;
    - `card_details` of the GET is `[("url", "https://www.google.com/search?q=x")]`.
  - `approvals.rs` `pending_what_and_details`.
  - Dart `approval_card_test.dart` (rewrite the page/site tests):
    - `web_card_what_line_and_url_once`: the what-line is found once; `find.textContaining('https://www.google.com/search?q=x')` finds one widget; `find.textContaining('www.google.com')` finds exactly two (the what-line and the URL); no `net:`, `Tool:`, `origin` or `method` text;
    - `page_card_buttons`: `Deny`, `Allow page`, `Allow site`, `Allow site and subdomains` (with `domain`), and the site hint naming `google.com`;
    - `subdomain_button_hidden_without_domain`;
    - `duration_applies_to_tapped_allow`: pick `Always`, then tap `Allow site and subdomains`, which gives `onAnswer(true, always, siteAndSubdomains)`; pick `Once`, then `Allow page`, which gives `(true, once, page)`;
    - `web_card_defaults_to_one_hour`;
    - `local_network_once_or_deny` and `pinned_same_origin_hop_names_device_and_keeps_site_options` (kept and adapted);
    - `post_card_offers_allow_only`;
    - `card_disables_after_answer` (kept).
- [ ] **Step 2: Run, expect FAIL.** `cd core && cargo test -p pidroid-core --features test-hooks capability:: --test approvals`; `cd ui && flutter test test/approval_card_test.dart test/inbox_test.dart test/conversation_test.dart`
- [ ] **Step 3: Implement.**
  - The Rust fields, and frb regenerated.
  - The card, top to bottom:
    1. the what-line: a `Text.rich` with `what_host` bold at its first occurrence, inside `Directionality(ltr)`;
    2. the detail fields: the URL as monospace `SelectableText` with no label;
    3. "The agent says", as today;
    4. the compact duration `SegmentedButton` (not on local cards);
    5. the site hint (page cards);
    6. the buttons, in a `Wrap`.
  - One `_scope` applies to every Allow. Its default follows Caps (D1), and `_scopePicked`/`_siteScope` go.
  - Wire `reach` through the gateway, the conversation, the Inbox and the shell.
  - Notifications are unchanged: `notification_json` still uses `description` and `site_allowed`.
- [ ] **Step 4: Run, expect PASS**, then `scripts/test.sh` (it includes the golden tests: update any card golden with `--update-goldens` and check the image by eye).
- [ ] **Step 5: Commit.** `git add` the files above `&& git commit -m "feat(approvals): a short card: one what-line, the URL once, page/site/subdomain buttons, one duration"`

### Task 7: Emulator journeys and the APK

**Files:**
- Modify:
  - `ui/integration_test/app_test.dart`;
  - `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`: `REDIRECTS` `"sub.html" to "http://www.example.com/page/article.html"`;
  - `core/pidroid-core/src/jni/mod.rs`, the debug rewrites ~L185: `http://example.com` and `http://www.example.com` go to the mock, next to `MOCK_PAGE_ORIGIN`. `.test` is not in the PSL, so the subdomain journey needs real-suffix names. They are debug-only: rewrites need `test-hooks`;
  - `docs/testing/user-journeys.md`.
- Check, no change expected: `scripts/emulator-selftest.sh`. The test count comes from `expected=`.

- [ ] **Step 1: Adapt and add the journeys.**
  - Adapt `answerCard` and every card tap to the new labels: `Allow page`, `Allow site`; the duration is picked before the Allow. Affected: J3, J8, J8b, J23, J24 and J26.
  - New `surface_updates_in_place` (J10c):
    1. Render a tracker with `callTool('render_ui', …)`. Its `Add task` button's event has `userMessage` = `pidroid-call:render_ui {"ui":"<a2ui>surface(\"tracker\") $/tasks/1 = {\"title\":\"Second\"}</a2ui>"}`, so the mock's answer to the action is the update.
    2. Pin it, then tap `Add task` **on Home**.
    3. Expected: Home shows `Second`. The conversation has one tracker surface showing `Second`, an `Updated "tracker" above` row, and no `Replaced below`.
  - New `web_subdomain_grant_redirect` (J8c):
    1. `web_fetch` `http://example.com/page/sub.html`. The card shows `web_fetch wants to open a page on example.com`, the URL once, and `Allow site and subdomains`.
    2. Tap that (1 hour, the default).
    3. Expected: the answer contains `heron`, and no second card appeared (the hop to `www.example.com` was covered).
  - New `tool_row_and_thinking` (J27): a `pidroid-call:read {"path":"/resources/skills/a2ui/SKILL.md"}` row. Expanded, it shows `path: /resources/skills/a2ui/SKILL.md` and no `_pidroid`. A thinking journey is added only if the mock can send a `thinking` block; else it stays covered by desktop `thinking_shows_in_feed` (say which in the doc).
  - `docs/testing/user-journeys.md`:
    - J3, J8, J8b and J10 are rewritten for the new card and in-place updates;
    - add J8c, J10c and J27 (Preconditions, Steps, Expected, Crosses);
    - the Coverage rows;
    - a "Last runs" line.
- [ ] **Step 2: Build and run.**
  - `scripts/emulator-selftest.sh ui`, which builds the debug APK, pushes it with `runcloud asset push` and runs on API 36, per `CLAUDE.md`. Expected: `SELFTEST DONE passed=<n> failed=0 expected=<n>`, with the new tests `PASS`.
  - Then `scripts/emulator-selftest.sh all`. Expected: `failed=0`. `core` covers the codemode admission path.
  - Record the dates and counts in the journeys file.
- [ ] **Step 3: Commit.** `git add ui/integration_test/app_test.dart ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt core/pidroid-core/src/jni/mod.rs docs/testing/user-journeys.md && git commit -m "test(emulator): in-place surface updates, subdomain grants and the new card"`

---

## Dependency

- **`psl` 2.1.270** (exact pin, Rust):
  - it is the most-used maintained Rust PSL crate (published 2026-12-02);
  - it is `no_std`, with the list compiled in, so there is no list file to ship or refresh at run time;
  - it covers the private section (`github.io`);
  - it pulls in `psl-types` 2.0.11.
- **The `publicsuffix` alternative** has more total downloads, but its last release was 2024-11-14, and it needs the list loaded at run time.
- The owner's rule allows a widely used package. The list goes stale only between PiDroid releases: bump the pin at each release.

## Owner decisions

- **D1, the duration default.**
  - The card now has one duration for every Allow (owner). Before, the site answer defaulted to 1 hour and the page answer to Once (owner 2026-12-02, UX final fix #3).
  - **Recommended:** preselect `1 hour` on page cards. That keeps the site default, and makes "Allow page" last an hour for that exact URL.
  - **Alternative:** preselect `Once`. Every Allow then defaults to this call only, and a site grant for an hour needs one more tap.
- **D2, `update_surface_data` is removed**, not kept beside the new path (recommended: one way to update, which is what misled the model). Extensions keep `pidroid:surface` `update()`.
- **D3, a deleted and re-created surface.** When the agent deletes and re-creates a pinned surface's id in the same conversation, the Home pin follows the new surface (reset, then filled). A `deleteSurface` alone leaves the pin, which belongs to the user. Recommended as written.
- **D4, no `policy.db` version bump** for the new `subdomains` target kind: old data stays readable, and no migration exists (Global Constraints). Say if a bump is preferred anyway; it is one line.

## Self-review

- **Coverage:**

  | Item | Task |
  |---|---|
  | 1: admission text, `codemode.md` Limits, 2c Known gap removed | 1 |
  | 2: full name and args; internals hidden; facts line | 2 |
  | 3: level reaches the request (pi-ai checked); thinking rendered collapsed; redacted note | 3 |
  | 4: update in place anywhere; Home updated; root cause; A2UI canvas model; agent docs | 4 |
  | 5a: no repetition | 6 |
  | 5b: buttons, duration, local and GET rules, notifications unchanged | 6 |
  | 6: PSL grant, scheme and port, IP and local excluded, no migration, the duckduckgo redirect test | 5 |
  | APK, emulator journeys, `user-journeys.md` | 7 |

- **Types:**
  - `subdomain_origin`/`domain_of`, `Target::Subdomains` and `AllowSubdomains` (Task 5) are used by Task 6 (`PendingApproval.domain` → `UiApproval.domain`; `UiReach::SiteAndSubdomains` → `AllowSubdomains`).
  - `compileUi(ui, state)` and `updatedIds` (Task 4) are read by `renderUiCall`/`surfaceTracks`.
  - `argsLines` and `detailsFacts` belong to Task 2 only; `ThinkingRow` and `UiItemKind::Thinking` to Task 3 only.
- **Review Focus:** each line has its test in Tasks 3, 4 and 5.
- **Proportion:** signatures, values, copy and test names. No function bodies.
