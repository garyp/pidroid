# PiDroid v2 Single-Path Approvals Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every capability a tool call needs reaches the user one way: the in-chat approval card, with the call parked until it is answered. That includes each redirect hop of `web_fetch`. Inbox "Permission needed" notices remain only for work that has no tool call to park. `request_grant` is only for asking ahead.

**Problem (owner, 2026-12-02).** After **Allow this page**, a same-site redirect fails:
- `web_fetch` → `fetch_open` → `Inner::fetch` follows the 302 in Rust;
- `redirect_hop` → `authorize_hop` → `Broker::authorize` is `CapabilityRequired` (`egress/mod.rs` L766–769);
- `Broker::refused` files a `CapabilityRequired` notice (`broker/mod.rs` L166–167), whose text says "Something PiDroid ran in the background needed…" (`ui/inbox.rs` L19–35);
- the tool's description then sends the model to `request_grant`, a second prompt.

**Architecture: where the park happens.** Rust no longer follows `web_fetch`'s redirects. The tool fetches with `redirect: "manual"`, and Rust returns the 3xx response with a checked, absolute `Location`. The tool then runs each hop through the **same broker gate** the `beforeTool` hook uses (`broker_check`, `Broker::gate`):
- `allow`: the tool rebinds the call's lease and fetches the hop;
- `ask`: the tool **parks itself** with Durable's tool park, `{ kind: "sleep", signals: [ApprovalSignal.key(approvalId)], checkpoint: { url, redirects } }`, on the same `ApprovalSignal` that `deliverApproval` already sends. The card is an ordinary pending approval of the call's own task, so the card, the notification, the Inbox list, delivery, cancel-on-end and the delivery that follows a restart are all unchanged;
- `deny` or `required`: an error result.

Once woken, `execute()` runs again from the checkpoint's hop URL, gates it again (Rust decides again) and fetches it fresh. Rust is still the only boundary: `fetch_open` still authorizes every hop with `Broker::authorize` and runs the SSRF filter on it.

Then two small rule changes:
- `Broker::refused` adds an Inbox notice only when the refused host call names **no live tool call** (`call` resolves to no task).
- The gate never adds one: its `required` verdict goes back to the call in the chat.

**Tech stack.** Pi Durable and pi-ai 1.7.0 (pinned in `runtime-js/package.json`; 1.7.0 is the latest, and its CHANGELOG entry is empty, so 1.6.1's park API is current). Rust 1.97.0, Flutter 3.50.1. **No new dependencies.**

## Upstream cross-check (2026-12-02)

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Durable tool parks | 1.7.0 `README.md` L392–430 "Tools that park"; `dist/harness/types.d.ts` L203–212 (`ToolPark`), L229–233 (`callId`, `wake`, `checkpoint`), L389 (`cancel?`); CHANGELOG 1.6.0 "Added: Tools that park"; example `test/examples/40-tool-waits-for-webhook.ts` (pi repo at 1.6.1; examples are not in the npm package) | `execute()` may return `{ kind: "sleep", signals, checkpoint }`. The call then holds no process. Once woken, it reruns with the same arguments, `api.checkpoint` and `api.wake`. "A restart while the call is parked runs no tool code." Its slot is `sleeping`, as for a gate. | Task 10 (web_fetch hop loop) |
| Durable gates | README L783–814 "Gates before a tool runs"; example `44-approval-gate.ts` | A `beforeTool` sleep reruns every hook on each wake, and "`beforeTool` never runs again" once the call passes. So a park *inside* `execute()` must rebind the lease itself (today `bindCall` happens only in the gate, `approvals.ts` L113–127). | Task 10 (`gateCall` shared by both) |
| Signals | README L214–261 | "One wait per key": each hop parks on its own approval id, which is unique per (task, request, attempt) (`approval_id`). An early signal wakes at once. | Task 10 |
| `afterTool` on abort | README L777: "`afterTool` sees every result a tool task writes, also the error results the Harness writes itself (… aborted)" | Stop while a hop is parked writes an aborted result, so the existing `afterTool` → `broker_task_ended` cancels the hop's card and ends its leases. No `cancel` hook is needed: nothing external is open while parked. | Task 10, Review Focus 5 |
| Parked detection | `runtime-js/src/ui-feed.ts` L349–357 `isParked` | Counts any `sleeping` tool slot, so a tool park reports `SubmitOutcome::Parked` like a gate. | Task 10 |
| Fetch `redirect: "manual"` | Node/undici `fetch` returns the real 3xx response with its `Location` for `manual` (not the browser's opaque redirect). Our shim supports only `follow` (`shims/globals.js` L1163–1165). | The shim accepts `manual` with Node's semantics. Nothing upstream (pi-ai, Durable) ships a fetch tool (the web-fetch header). | Task 10 |

No upstream capability does per-hop approval itself. The custom part is the hop loop (about 40 lines of JS) on top of the upstream tool park and the existing gate.

## Design details

- **The hop loop** (`web_fetch` `execute`). Start at `hop = api.checkpoint ?? { url: args.url, redirects: 0 }`. For each hop:
  1. `gateCall(api.taskId, "web_fetch", declareWebFetch({ url: hop.url }), nested)` (`nested = api.callId.includes("/")`, Durable's nested call ids are `<callId>/<key>`, types L1090ff);
  2. on `run`: `bindCall(context, lease)`, then `fetch(hop.url, { method: "GET", redirect: "manual", signal, pidroidContext: context })`;
  3. a 301/302/303/307/308 with a `Location` cancels its body (`res.body?.cancel()`, which is `fetch_abort`). The hop is `{ url: location, redirects: hop.redirects + 1 }`, and the loop goes on. Anything else is the final response, read as today.
  - Hop 0 on a fresh call gates again after `beforeTool`. That is idempotent: the same lease token, already open, and no new card. One code path also covers a rerun after a wake.
- **Cards and scopes per hop.** A hop is a page request (`net:<origin>`, `GET`, its exact URL), so its card is today's page/site card:
  - **Allow this page**: Once (a lease on this call), 1 hour or Always, for that hop's URL;
  - **Allow this site**: defaults to 1 hour (Task 11), and covers this hop and every later same-origin hop of this and later calls;
  - **Deny**.
  - A hop that an existing grant or lease covers gets no card (the gate returns `allow`): a site grant, an earlier page grant for that URL, or a lease of this call.
  - A cross-origin hop is always its own `net:<other>` request: it gets a card unless `<other>` is granted.
  - A page lease for hop *n* does not cover hop *n+1* (ruling B3 is unchanged). It now means **another card**, not a refusal.
- **The redirect limit.** `web_fetch.MAX_REDIRECTS = 10`, the same as egress's `MAX_REDIRECTS`. It is counted in the checkpoint across parks: the 11th redirect fails `more than 10 redirects`. Rust's `follow` mode keeps its own limit of 10 for every other `fetch`.
- **Security checks per hop** (Rust, unchanged and now also in `manual` mode):
  - the scheme (http/https, else `OriginNotAllowed`);
  - the placeholder rule on the `Location` (`secrets::check_location`) and on the hop;
  - `Broker::authorize` of `net:<origin>`;
  - the SSRF filter at connect (DNS and literal).
  - **New, Owner question 1:** in `manual` mode, a `Location` whose host is a blocked IP literal (`ssrf::is_blocked`) is refused `SsrfBlocked` (audited) before the 3xx reaches JS, so no card can ever offer a LAN or loopback address that a remote server picked.
- **While parked.** Nothing is open:
  - the 3xx body was cancelled before the park;
  - no connection, body-table entry or `fetch_open` is pending;
  - the per-hop header timeout (`EgressConfig::header_timeout`) restarts with the hop's fresh request after the wake;
  - time spent parked counts against no timeout (an approval has no deadline, as for the gate today).
- **After a restart while parked**, no tool code runs. Rust delivers the answer at boot (`undelivered`), and `execute()` reruns from the checkpoint and refetches the hop URL: GET only, `replay: "safe"`.
- **Stop or abort while parked:** the aborted result runs `afterTool`, then `broker_task_ended`, which cancels the hop's approval, so the card leaves.
- **Notices.**
  - `Broker::authorize` notices only when `call` names no live task.
  - `Broker::gate` never notices: its nested and pending-cap `required` verdicts go back to the call.
  - Notices therefore remain for host calls with no tool call to park on: an extension's plain `fetch` without `pidroidContext`, scheduled or background work, and the agent's `private_fetch`.
  - Neutral text (Copy table).
- **`request_grant`** stays as it is (card, `once_allowed: false`). Only its description and `web_fetch`'s change, so that a fetch never sends the model there.

### Copy

| Where | Text |
|---|---|
| `CapabilityRequired` notice body (with covers) | `A request for "<capability>" was refused because it could not be asked in a chat. Allow it here for <covers>, or dismiss.` |
| same, no covers | `A request for "<capability>" was refused because it could not be asked in a chat. Allow it here, or dismiss.` |
| `CapabilityOverflow` body | `PiDroid refused more permission requests today than the Inbox lists. Each one is in Settings → Activity.` |
| `web_fetch` description (tail, after the output sentence) | `Each page and each redirect it follows needs the user's approval, which is asked in the chat while the call waits; they may allow that page or the whole site. A page the user denies fails with CapabilityDenied.` |
| `request_grant` description | `Ask the user ahead of time for a capability that work outside this chat will need later, such as a scheduled task or an extension running in the background. Tool calls in the chat, web_fetch included, ask the user themselves when they need something: do not call request_grant to retry them. The user sees an approval card with your reason. For a web page, the user may allow just that page or the whole site.` |
| Card, page request, scope `Once` selected | site button reads `Allow this site (1 hour)` |

## Global Constraints

- The Global Constraints of plans 1a through the UX batch still apply. Rust is the only security boundary, and JS is flow control: `fetch_open` authorizes every hop whatever JS gated.
- No migration code, and no stored format changes: the approvals and grants tables are unchanged, and a checkpoint is new Durable state of a new shape only.
- Run `scripts/test.sh` before each commit. Commit each file by path.

## Review Focus

1. **Open redirect to another origin.** A granted page (or site) on `PAGE` 302s to `OTHER/x`. The call parks on a card for `net:OTHER GET OTHER/x`, and `OTHER` gets **no** request until the card is allowed; Deny returns `CapabilityDenied`. Test: `web_fetch.rs` `other_origin_redirect_asks_for_hop`.
2. **Redirect loops.** `/a` → `/b` → `/a` …, with the site granted: no card, and after 10 redirects the result is `more than 10 redirects` with 11 requests. With page grants only, each distinct URL asks at most once per call, and a repeat is covered by its lease. Test: `redirect_loop_stops_at_limit`.
3. **A hop to a private address.** A `Location` of `http://10.0.0.1/x` is `SsrfBlocked` with no card. A hostname that resolves to a private address is still blocked at connect, after its card. Tests: `egress.rs` `manual_redirect_to_private_literal_refused`, `web_fetch.rs` `redirect_to_private_literal_no_card`.
4. **JS gates around Rust.** A tool or extension that skips `gateCall` and fetches a hop directly with `call` set is still `CapabilityRequired` from `Broker::authorize`, now with **no** notice. A fetch with no `call` still notices. Tests: `broker.rs` `authorize_refusal_in_call_adds_no_notice`, `authorize_refusal_notices`.
5. **A parked hop that is abandoned.** Stop while it is parked: the card leaves, nothing is delivered, and no notice is left. A restart while it is parked: the answer is delivered at boot, and the call refetches the hop. Tests: `hop_park_cancelled_by_abort`, `hop_answer_while_stopped_delivered_on_boot`.

## File structure

| Path | Change |
|---|---|
| `core/pidroid-core/src/egress/mod.rs` | `OpenArgs.redirect`; `manual` mode in `Inner::fetch`; `manual_location` |
| `core/pidroid-core/src/shims/globals.js` | `Request` accepts `redirect: "manual"`; `fetch` passes it to `fetch_open` |
| `core/pidroid-core/src/broker/mod.rs` | `refused(…, notice: bool)`; `authorize` notices only with no live call |
| `core/pidroid-core/src/broker/approvals.rs` | `gate` passes `notice: false` |
| `core/pidroid-core/src/ui/inbox.rs` | notice and overflow text |
| `runtime-js/src/approvals.ts` | `gateCall` (the verdict mapping moved out of the approvals built-in) |
| `runtime-js/src/builtins/approvals/index.ts` | uses `gateCall` |
| `runtime-js/src/builtins/web-fetch/index.ts` | hop loop, park, `MAX_REDIRECTS`, description, header comment |
| `runtime-js/src/builtins/request-grant/index.ts` | description |
| `ui/lib/trusted/approval_card.dart` | site button: Once → 1 hour |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md` | J8b, J23 |

---

### Task 10: Single-path approvals: per-hop cards for web_fetch, notices only without a call

**Files:**
- Modify: `core/pidroid-core/src/egress/mod.rs`, `core/pidroid-core/src/shims/globals.js`, `core/pidroid-core/src/broker/{mod,approvals}.rs`, `core/pidroid-core/src/ui/inbox.rs`, `runtime-js/src/approvals.ts`, `runtime-js/src/builtins/{approvals,web-fetch,request-grant}/index.ts`
- Test: `core/pidroid-core/tests/{broker,egress,web_fetch,ui_inbox,shims}.rs`, `core/pidroid-core/src/ui/inbox.rs` (unit test at L442), `runtime-js/test/web-fetch.test.mjs`, `runtime-js/test/tool-views.test.mjs` (if it pins descriptions)

**Interfaces:**

```rust
// egress/mod.rs
struct OpenArgs { /* … */
    /// "follow" (default) or "manual"; anything else is `Network("bad redirect mode")`.
    #[serde(default, deserialize_with = "lenient")]
    redirect: Option<String>,
}
/// `manual`: the 3xx `Location` checked as a hop target and made absolute against `base`:
/// ASCII, the placeholder rule (`secrets::check_location`, audited), http(s) else
/// `OriginNotAllowed`, and an IP-literal host that `is_blocked` is `SsrfBlocked` (audited).
fn manual_location(&self, base: &Url, raw: &HeaderValue, ext: Option<&str>) -> Result<Url, EgressError>;
// In `fetch`, manual mode breaks out of the loop at the first response. For a 301/302/303/307/308
// with a Location, the head's `location` header is replaced by `manual_location(..)?.as_str()`.

// broker/mod.rs
fn refused(&self, req: &CapabilityRequest, denied: bool, ext: Option<&str>, notice: bool);
// authorize: self.refused(req, denied, ext, task.is_none());  gate: notice = false
```

```ts
// runtime-js/src/approvals.ts
export type GateOutcome =
  | { kind: "run"; lease: string }
  | { kind: "ask"; approvalId: string }
  | { kind: "refused"; text: string }; // "CapabilityDenied: …" / "CapabilityRequired: …", as the gate blocks today
/** One broker_check pass; the approvals built-in's verdict mapping, moved here unchanged. */
export async function gateCall(
  taskId: string, tool: string, requests: CapabilityRequestJson[], agentSays: string | undefined, nested: boolean,
): Promise<GateOutcome>;

// runtime-js/src/builtins/web-fetch/index.ts
export const MAX_REDIRECTS = 10;
type Hop = { url: string; redirects: number };
const webFetch = defineTool<typeof parameters, JsonValue, Hop>({ /* … */ });
// execute: the hop loop (Design details); `ask` → return { kind: "sleep", signals: [ApprovalSignal.key(id)], checkpoint: hop }
```

- [ ] **Step 1: Write the failing tests.**
  - `broker.rs`:
    - `authorize_refusal_in_call_adds_no_notice`: `gate("t1", "update_surface_data", [surface], None, false)` gives `Allow { lease }`. `authorize(net_url(o, o/x), None, Some(&lease))` is `Err(Required)`, and `capability_notices == 0`. The same `authorize` with `None` makes it `1`.
    - `nested_never_parks` and `pending_capped`: their `capability_notices` is now `0`.
    - `authorize_refusal_notices` and `capability_notices_capped_per_day` are unchanged.
  - `egress.rs`:
    - `manual_redirect_returns_hop`: granted `/a` returns 302 `Location: /b`. JS `fetch(o/a, { redirect: "manual" })` gives `status === 302`, `headers.get("location") === "<o>/b"` (absolute) and `redirected === false`. The server saw only `/a`.
    - `manual_redirect_to_private_literal_refused`: the `Location` is `http://10.0.0.1/x`. The call is refused `SsrfBlocked`, and an `SsrfBlocked` audit event is recorded.
    - `manual_redirect_placeholder_location_refused`: a `Location` holding `PLACEHOLDER_MARKER` gives `PlaceholderMisuse`.
    - `bad_redirect_mode_refused`: with `redirect: "error"`, the shim throws `TypeError` and no request is sent.
    - `redirect_methods`, `ssrf_redirect_to_private_blocked` and `lease_covers_redirects_and_repeats` (follow mode) are unchanged.
  - `shims.rs` `request_redirect_manual`: `new Request(u, { redirect: "manual" }).redirect === "manual"`.
  - `web_fetch.rs`. Each test also asserts that `capability_notices` (from `agent.notices()`) is `0`.
    - `page_once_redirect_asks_for_hop` (replaces `same_origin_redirect_after_once`): `/a` returns 302 to `/b`. Answer the first card `Allow(Once)` and resume. Then exactly one card is pending: tool `web_fetch`, request `net_url(PAGE, PAGE/b)`, and the **same `task_id`** as the first. Answer it `Allow(Once)` and resume. The last result is `HTTP 200 http://page.test/b (text/plain)\nb`, and the paths are `["/a", "/b"]`.
    - `site_once_covers_same_origin_redirect`: kept unchanged, with no second card.
    - `other_origin_redirect_asks_for_hop` (replaces `redirect_to_other_origin_is_refused` and `site_grant_does_not_cover_other_origin_redirect`): after `allow_always(PAGE)`, or after `AllowSite(Always)` in the second case, a card for `net:<other>` is pending, and `other.requests()` is empty. `Deny(Once)` gives a result starting `CapabilityDenied: Denied by the user: net:<other>`, and `other` got nothing.
    - `redirect_loop_stops_at_limit`: `allow_always(PAGE)`, with `/a` and `/b` redirecting to each other. The result starts `more than 10 redirects`, `pages.requests().len() == 11`, and no card was ever pending.
    - `redirect_to_private_literal_no_card`: `allow_always(PAGE)`, `/a` returns 302 to `http://10.0.0.1/x`. The result starts `SsrfBlocked`, and no card is pending.
    - `hop_park_cancelled_by_abort`: parked on the hop card, then `debug_call("agent", "debugAbort", "[]")` and resume (as `approvals.rs` `task_end_cancels_pending`). Nothing is pending, and `undelivered()` is empty.
    - `hop_answer_while_stopped_delivered_on_boot`: parked on the hop card, then `close`, then `Allow(Once)` through `ApprovalChannel::offline`, restart and resume (as `answer_while_stopped_delivered_on_boot`). The last result is the `/b` page, and the paths are `["/a", "/b"]`.
  - `ui_inbox.rs` and the `inbox.rs` unit test at L442: the expected body is the new Copy text.
  - `web-fetch.test.mjs`:
    - `description_asks_in_chat`: the description matches `/each redirect it follows needs the user's approval/` and does not match `/request_grant/`.
    - `max_redirects_matches_egress`: `MAX_REDIRECTS === 10`.
  - `web-fetch.test.mjs` `request_grant_description_ahead_only`: matches `/ahead of time/` and `/do not call request_grant to retry/`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm test`, then `cd core && cargo test -p pidroid-core --features test-hooks --test broker --test egress --test web_fetch --test ui_inbox --test shims`. Expected: FAIL; `web_fetch.rs`'s new tests fail on `CapabilityRequired` and a notice.
- [ ] **Step 3: Implement.**
  - **Egress:**
    - add `OpenArgs.redirect`, the manual break and `manual_location`;
    - update the module docs: "Redirect hops" now describes both modes, and `web_fetch` uses `manual`;
    - in the shim, accept `manual` (still refuse `error`) and send `redirect` only when it is `manual`.
  - **Broker:**
    - add `refused(…, notice)`;
    - update the docs of `authorize`, `refused` and `gate`;
    - keep the audit unchanged: every refusal is still audited.
  - **Inbox text:** the Copy table.
  - **JS:**
    - move the verdict switch out of `builtins/approvals` into `gateCall`. The `beforeTool` hook maps `run` to `bindCall` plus `undefined`, `ask` to `{ sleep: { signals: [ApprovalSignal.key(id)] } }` and `refused` to `{ block: text }`, with the same texts as today;
    - in `web_fetch`, add the hop loop (Design details) and rewrite the header comment: the last paragraph's "no silent follow, no second card" becomes "each hop is gated and may park on its own card";
    - change `failed()`'s doc, which no longer points to `request_grant`;
    - write both descriptions from the Copy table.
- [ ] **Step 4: Verify.** Step 2's commands pass. `--test approvals` (`request_grant_flow`, `broker_check_invalid_and_nested`) and `--test app` pass unchanged, and so does `scripts/test.sh`.
- [ ] **Step 5: Commit.** `git add` the files above by path, then `git commit -m "feat(web_fetch): every redirect hop asks on the in-chat card; notices only for work with no call"`.

### Task 11: Site default 1 hour on the card; emulator journeys J8b and J23

**Files:**
- Modify: `ui/lib/trusted/approval_card.dart`, `ui/integration_test/app_test.dart` (`web_site_grant_and_redirect`, `request_grant_then_fetch`), `docs/testing/user-journeys.md` (J8b, J23, Coverage)
- Test: `ui/test/approval_card_test.dart`

**Interfaces:**
- `ApprovalCard`: **Allow this site** answers `onAnswer(true, _scope == UiScope.once ? UiScope.oneHour : _scope, true)`. When `Once` is selected, its label reads `Allow this site (1 hour)`. Nothing else changes: **Allow this page** and **Deny** use `_scope`.

- [ ] **Step 1: Write the failing tests.**
  - `approval_card_test.dart`:
    - `site_defaults_to_one_hour`: `netApproval()` at the default scope shows `Allow this site (1 hour)`, and a tap answers `(true, UiScope.oneHour, true)`.
    - `site_uses_chosen_scope`: select `Always`; the label is `Allow this site`, and a tap answers `(true, UiScope.always, true)`.
    - `page_request_offers_page_and_site`: its site expectation becomes `oneHour`.
  - `app_test.dart` `web_site_grant_and_redirect` (J8b), rewritten:
    1. Revoke the page.test grants, then `web_fetch` `http://page.test/page/moved.html`. A card appears; answer **Allow this page** (Once).
    2. A **second card** appears for `http://page.test/page/article.html`: wait for `cardWith(tester, 'article.html')`, and check that the first card is gone. **Allow this page** gives an answer with `heron`.
    3. Go to Inbox and wait for `Nothing needs you.`: no notice.
    4. Revoke the grants again, then fetch the same URL. Answer **Allow this site (1 hour)**, then `answerWithoutCard(…, 'heron')`: no second card.
    5. Revoke at the end so later tests start clean.
  - `request_grant_then_fetch` (J23): unchanged in its steps. The card's default is already 1 hour (`onceAllowed: false`). Check only that the result text is still `Granted net:http://page.test. Retry the original call.`
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/approval_card_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The card change.
  - Update `docs/testing/user-journeys.md`:
    - **J8b Expected:** "with the page answer, the redirect raises a second card for `…/article.html` in the chat (Allow this page, then the answer carries `heron`), and the Inbox stays empty. With the site answer (1 hour), the redirect is followed with no second card."
    - **J8b Crosses:** add "JS `web_fetch` hop loop → Durable tool park".
- [ ] **Step 4: Verify.** Run `cd ui && flutter test`. Then the emulator suite (CLAUDE.md run.cloud notes: upload with the `runcloud` CLI), with the `ui` group including `web_site_grant_and_redirect` and `request_grant_then_fetch`. Record the counts in user-journeys "Run notes".
- [ ] **Step 5: Commit.** `git add ui/lib/trusted/approval_card.dart ui/test/approval_card_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(ui): Allow this site defaults to 1 hour; J8b asks for the redirect hop in the chat"`.

## Owner questions

1. **A redirect to a private or loopback IP literal** (e.g. `Location: http://192.168.1.1/`).
   - **Recommended:** refuse it `SsrfBlocked` in Rust with no card (Task 10 `manual_location`). A remote server should never get to make the user's card offer a LAN address. A direct `web_fetch` of such a URL still asks, as today.
   - Alternative: card it like any hop (today's rule for a granted literal origin).
2. **The notification's "Allow site once"** (added 2026-12-01, owner answer 3).
   - **Recommended:** make it "Allow site for 1 hour", to match the card's new site default. That changes one Kotlin label and the JNI scope string, plus `all/notify` `approvalActionsRequireUnlock`, to be added to Task 11.
   - Alternative: keep "Allow site once", so the notification stays the one place offering a site lease for this call only.

## Owner answers (2026-12-02, binding)

1. **A redirect hop to a private or loopback address asks on a card** (not refused). The card must say plainly that
   the hop goes to a private/local network address (e.g. "a device on your local network"), never offers
   "Allow this site" for it (page or deny only), and the check uses the address egress actually connects to (so a
   public hostname that resolves to a private address is treated the same — no DNS-rebinding bypass). A site grant
   for a public origin never covers it (it is a different origin anyway). Direct requests keep their current rules.
2. **The notification's site action becomes "Allow site for 1 hour"** (JNI scope and Kotlin label), matching the
   card's default.

Note: the card's "Allow this site" default of 1 hour is already done in the UX-batch final fix wave (item 3); Task 11
keeps only the journey rewrite and the notification change.
