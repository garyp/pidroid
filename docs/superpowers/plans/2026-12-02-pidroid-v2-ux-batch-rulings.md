# UX batch — rulings and owner decisions made during execution

Every decision recorded in the UX batch execution ledger (`.superpowers/sdd/2026-12-01-pidroid-v2-ux-batch/progress.md`) and its pre-flight scan (`preflight.md`, Q1–Q15), in order. Plan: `docs/superpowers/plans/2026-12-01-pidroid-v2-ux-batch.md`. Owner decisions start with "Owner". Rulings were made by Claude on the owner's behalf; each says what it costs if wrong. Limits accepted at the final review are in "Known limits / deferred" at the end.

## Owner decisions

- Owner 2026-12-01 (app notes, recorded in the plan 2b rulings): the UX batch runs after plan 2b and before plan 2c. Task 0 is carried from the 2b final review.
- Owner 2026-12-01 (plan questions; the plan's "Owner questions" section):
  1. New conversations start from a fixed default model and thinking level set in Settings (`Default model`, `Default thinking level`), not from the shown conversation's choice; the chat picker changes only the current conversation. Stored as rows of `policy.db`'s existing `settings` table, with no schema bump (pre-flight Q8).
  2. Literal-valued A2UI inputs: the catalog bind-to-edit note only (as recommended).
  3. Notifications get "Allow site once" too (Kotlin `ApprovalNotifier`/`ApprovalReceiver`, the JNI scope string `site-once`, unlock required like "Allow once"). Rust still decides; the action maps to `ApprovalAnswer::AllowSite(Once)`.
  4. Date range: today ± 100 years when the agent gives no bounds (as recommended).
- Owner 2026-12-01 (Task 5): no silent fallback to another model. If the default or a conversation's model is gone, the user is made to pick (later: a new provider if the provider is gone). This superseded the Task 5 review's `resolveAgent` fallback.
- Owner 2026-12-01 (Task 6b): asked whether Task 6 used Pi's own context tracking; it did not, which led to Task 6b (below).
- Owner 2026-12-02: after the UX batch, build a new arm64 APK for the owner, then continue with plan 2c (codemode).
- Owner 2026-12-02: "Allow this site" on the in-app card defaults to 1 hour; the user can still pick another duration on the card. The notification's "Allow site once" is unchanged.
- Owner 2026-12-02: approvals go through one path. The final fix wave's item 1 (a stopgap: no Inbox notice for refusals inside a call, and a `web_fetch` description pointing at `request_grant`) is dropped and not implemented. It is replaced by UX-batch Task 10, planned after the fix wave: every capability a tool call needs, each redirect hop included, pauses the call on the same in-chat approval card; `web_fetch` follows redirects hop by hop through the gate; Inbox `CapabilityRequired` notices only for work with no conversation; `request_grant` only for asking ahead.

## Pre-flight rulings (Q1–Q15)

All accepted as written in `preflight.md` ("Ruling: accept Q1–Q15 as proposed"; notably Q5, Q8 and Q12). They correct plan text against the code as built.

- Q1 (Task 0): the two M1 tests are rewritten in place under the new names rather than new tests added beside them. Cost if wrong: duplicated setup, and the old tests fail.
- Q2 (Task 0): `ConverterFailed(load_error_text("preparing its files took longer than 30 s"))`; Task 0 commits by explicit paths. Cost if wrong: copy churn only.
- Q3 (Tasks 3, 4, 9): the owner's notification "Allow site once" work goes into Tasks 3 (Rust: `notification_json` `siteAllowed`, JNI `site-once`), 4 (Kotlin, `SelfTest.kt`) and 9 (journey, `emulator-selftest.sh notify`). Cost if wrong: the owner answer is not implemented.
- Q4 (Task 3): Task 3 also does the Dart compile fixes (`site: false` in `rust_gateway.dart`, `siteAllowed:` in the `UiApproval(` fixtures); Task 4 keeps the behaviour. Cost if wrong: one commit where `ui/` does not compile.
- Q5 (Task 3): `site_allowed` only for `Params::Net` with method `GET`. Cost if wrong: "Allow this site" on an extension's POST card grants every method on that origin.
- Q6 (Task 4): keep the `request_grant` result text; the new tool descriptions cover it. Cost if wrong: at most one extra card. (Revisited by the final review: fix #4 below.)
- Q7 (Task 4): move `tool_details` to `tests/common` for `approvals.rs` instead of a fourth copy. Cost if wrong: a review "duplicated logic" defect.
- Q8 (Task 5): the default is a row in the existing `policy.db` `settings` table (budget limits already use it), so no schema bump to 6; the owner was told, since their answer assumed a bump. Cost if wrong: a one-line bump later.
- Q9 (Task 5): `BootConfig` gains `thinkingLevel`, filled from the stored default with `modelId`; `createConversation(agent)` gets the default from Rust on each call; no JS setter. Cost if wrong: a stale default until restart.
- Q10 (Task 8): the Settings default rows are disabled while the runtime is not running (`models()` needs it). Cost if wrong: an empty picker with no key.
- Q11 (Task 5): accept boot-model image limits (one provider, same limits) and correct `configuredModel`'s comment. Cost if wrong: an image sized for the wrong model.
- Q12 (Task 8): the stats-line text goes inside `AgentContentFrame`, as `ConversationTitle` does. Cost if wrong: runtime text in trusted chrome.
- Q13 (Task 8): the picker sends the current level and Rust/upstream clamps (pi-ai `clampThinkingLevel`); the line shows the clamped level from the push. Cost if wrong: duplicated clamping logic.
- Q14 (Task 7): the route handler closes the drawer with `ScaffoldState.closeDrawer()` (scaffold key); `popUntil(isFirst)` does not. Cost if wrong: `inbox_route_closes_drawer` fails.
- Q15 (Tasks 7, 9): the bar-dependent tests go into Task 7's files and commit, and the `selectedIndex` read in `app_test.dart` into Task 9. Cost if wrong: `flutter test` red at Task 7.

## Rulings during execution

- Ruling: accept Q1–Q15 as proposed. Cost if wrong: small rework in the owning task.
- Ruling (Task 3, carried to Task 4): a site grant covers every method on the origin (`Target::Any`), not just reads, so card and notification copy must not suggest read-only; Task 4 added the coverage line `"Allow this site" covers any request to <origin>, not just this page.` and the controller added it to the plan's Copy table. Cost if wrong: a user reads a site grant as read-only.
- Ruling (Task 5 review, I1; superseded the same day): `BootConfig` carries `builtinModelId`, and a stored default naming a dropped model fell back to the built-in model. Superseded by the owner's no-silent-fallback decision and the next ruling. Cost: none (replaced before completion).
- Ruling (Task 5 fix round, supersedes the fallback): a typed `model_unavailable` error on `new_conversation` and on submit with an unavailable model; `default_agent` reports availability; boot never creates a conversation on an unavailable model; Task 8's UI opens a required picker on `model_unavailable`. Cost if wrong: a user with a dropped default must pick before chatting (intended).
- Ruling (Task 6b, controller-added after the owner's question): after Task 7, `ui-feed.ts` switches to pi-ai's exported estimator (`utils/estimate`: `calculateContextTokens`, `estimateContextTokens`), mirroring Durable's unexported `estimateContext` (`compaction.js`: head marker, the last usage above 0, trailing messages estimated); the Task 6b fix round also drops the stop reasons Durable drops (aborted, error, deferred). An upstream request to export `estimateContext` is optional. Cost if wrong: the stats line's context figure drifts from what Durable compacts on.
- Ruling (Task 8 review, I1): `UiNotice.conversation_id` from `notice_conversation`, filtered by `visible_conversation_id`, so an Inbox notice's Retry goes through `withModelPick`; also (owner rule: never a dead end, the picker always reachable) a `Choose model` chip when the stats are absent, a fixed text for an unavailable id, errors visible inside the sheets, and a guard against rapid taps. M2 and M7 deferred. Cost if wrong: a refused retry with no way to pick a model.
- Ruling (Task 8, item 3 partial): accept the runtime model id inside Rust's `model_unavailable` text (charset-validated by `valid_model_id`, capped); the final review may drop it. Cost if wrong: a runtime-reported id in trusted chrome. (The final review did: fix #2.)
- Ruling (Task 9 review, I1): J8b revokes `page.test` grants at its start and adds a negative step (a page-only grant: the redirect is still refused; then a site grant: it passes), with the doc preconditions fixed; `emulator-selftest.sh` replaces its 2 s sleeps with a settle-and-reread tap. Cost if wrong: a vacuous redirect check, or flaky notification taps.
- Ruling (final review): the final fix wave is #1–#6 and this document; #7–#9 are left. Owner 2026-12-02 then dropped #1 (above). Cost if wrong: as listed under Known limits.

## Rulings in the final fix wave (2026-12-02)

- Fix #1 (dropped by the owner, not implemented): see Owner decisions. Until Task 10 lands, a same-site redirect after "Allow this page" is still refused inside the call and still adds an Inbox notice whose text says "Something PiDroid ran in the background needed …".
- Ruling (#2): Rust's `model_unavailable` text names no model: `The default model is no longer available; choose another` and `This conversation's model is no longer available; choose another`. `AppError::ModelUnavailable` keeps the id for code and tests only. Cost if wrong: the user does not see which model went away (the stats line and Settings show its name where pi-ai still lists it).
- Ruling (#3, the owner's 1-hour default): the card's duration selector stays shared; until the user picks a duration on the card, "Allow this site" answers 1 hour while "Allow this page" keeps the page default (Once when allowed). A picked duration applies to both buttons. The coverage line names the site answer's duration: `for 1 hour`, `for this call only` or `until you revoke it`. Cost if wrong: a user who wants the site once must tap another duration and then Once (tapping the already-selected Once segment does nothing).
- Ruling (#4): `request_grant`'s result is `The user answered. Retry the original call.`, plus ` If they allowed only that page, other URLs still need approval.` for `net` with a URL (JS cannot know which answer was given); the row's view shows `details.asked`, `Asked for <capability>`. Cost if wrong: the model may still guess wrongly whether a site was allowed, at most one extra card.
- Ruling (#5): the Settings tab passes `shown` to `DefaultAgentTiles`, which reads the default again each time the tab is shown while running (the shell keeps hidden tabs built in an `IndexedStack`). Cost if wrong: one extra `defaultAgent` + `models` call per visit.
- Ruling (#6): an unreadable or invalid stored default row is no default (`read_default` returns `None`, logged): `default_agent` reports `("", "off", unavailable)`, `new_conversation` is `model_unavailable` (default), and boot passes an empty model id (which pi-ai never lists), so it creates no conversation. Picking a default overwrites the row. Cost if wrong: a corrupt row makes the user pick a model before chatting (intended by the owner's rule).

## Known limits / deferred

Accepted at the final review (triaged "leave"):

- Task 0: the Unavailable text says "it will load on the next start" when shown on activate ("try again shortly" would fit); `ConverterFailed` says 30 s under a test wall.
- Task 1: no length cap or lazy rendering for a very long reply (not a regression).
- Task 2: one bound given far outside today ± 100 years gives an inverted range, and upstream falls back to years 1–9999.
- Task 3: the audit row cannot tell a site answer from a page answer; no test for an https→http downgrade with a site grant; the `answer` doc comment's wording.
- Task 4: `ApprovalCard._origin()`'s fallback prints the `net:` prefix (unreachable); no site-card double-tap test.
- Task 5: a run parked on an approval when its model disappears is not checked (resuming fails as a run failure); boot without `builtinModelId` would throw (unreachable).
- Task 6: `agent_stats_capped` could assert `<= 128` more tightly.
- Task 7: no test for a route with a sheet over the open drawer; no Back-on-Home-with-drawer test; the AppBar keeps its last title while not running; the drawer search resets on each open; a partial drag counts as closed.
- Task 8: a submit refused while no conversation is shown gives only a snackbar (a short window); the non-required picker's chips do not follow the clamp (final review #9); a `RunFailed` notice with a stored id `"1"` (unreachable) would retry without the picker.
- Task 9: J23 relies on J8's Once default (no revoke of its own); the unsettled-node timeout fallback still taps; the `tap?` branch lacks a re-read.
- Final review #7: `contextTokens` is recomputed on each push (bounded by the window). #8: `findItemIndexCallback` is a linear lookup (fine at the window's sizes).
- Owner notes at the final review: the date picker is fixed only in part (Flutter's `YearPicker` bug at large text scale; upstream issue drafted in the Task 2 report); "asked twice" and the redirect prompt are fixed only in part (fix #4; the rest is Task 10).

Declined to judge (accepted residuals):

- The frb-generated files.
- The full step logic of `app_test.dart` beyond the batch's journeys.
- Upstream `estimateContext` internals beyond what Task 6b mirrors.
- The golden images' pixels.
- Grants are not per extension (predates the batch).
