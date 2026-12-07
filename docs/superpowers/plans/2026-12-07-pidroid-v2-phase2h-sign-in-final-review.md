# Phase 2h (provider sign-in) — final whole-branch review

- Range: 678db28..f6293b3 (HEAD), from `final-review.diff`. Read-only review; nothing was built or run.
- Read in full: `signin/*`, `egress/auth_http.rs`, `providers/oauth.rs`, `ui/signin.rs`, the Kotlin `signin/*`, `sign_in_sheet.dart`, `oauth-stubs.ts`.
- Read as diffs: egress, secrets, registry, agent, app, frb API, `HostChannel.kt`, the manifest, `providers_page.dart`, `providers.ts`.
- Tests: names of all four `signin_*` suites, and the bodies of the ones named below. The Flutter widget tests, the mock OAuth server and the generated frb/Pigeon code were not read line by line.
- Test results quoted are the Task 14 report's, not re-run here.
- The working tree gained uncommitted edits during the review (`app.rs`, `jni/*`, `waker.rs`, `SelfTest.kt`, `Waker.kt`, the emulator script). They are outside this range and were not reviewed; line numbers are HEAD's.

## Strengths

- **The security boundary holds.** PKCE, `state`, the listener, the exchange, refresh and storage are all in Rust. Kotlin and Dart get only the authorize URL. JS gets only the placeholder and a `credential: "oauth"` flag (`oauth-stubs.ts`, `providers.ts`).
- **The listener treats every request as hostile** (`signin/listener.rs`):
  - it binds `Ipv4Addr::LOCALHOST` only;
  - it checks path, then `state`, then `error`, then `code`, with constant-time compares, and a parameter given twice counts as missing;
  - one atomic claim is shared with paste, cancel and the timeout, so a code is exchanged at most once;
  - requests, connections, head size and read time are capped, and every page carries `no-store`, a CSP and `nosniff`;
  - the exchange runs on its own task, so a client that disconnects cannot abandon it.
- **Refresh is race-safe by construction** (`signin/refresh.rs`). There is no expiry cache. Each provider has one lock, and the entry is re-read under it. The write goes through `SecretStore::replace_if`, keyed on the refresh token that was renewed, so a sign-out or a new sign-in during a refresh wins. The refresh runs on the core runtime, and `Agent::close` waits for it.
- **Egress ordering is right** (`egress/mod.rs:977-996`). Placeholder misuse is checked in a dry run before any refresh, so a refused request never triggers one. An expired sign-in has an empty value that is never sent.
- **`AuthHttp` is tight**: an origin allowlist from the table, no redirects, the SSRF resolver, a 30 s total timeout, a 64 KiB cap, and errors that never carry body text.
- **Redaction is thorough.** Every token-holding type has a hand-written `Debug`, and the authorize URL is redacted in `SignInStart` and `UiSignIn`.
- **The tests check real behaviour.** `no_token_exposure` scans UI results, audit rows, the boot config and captured logs for the mock's tokens and codes. `concurrent_requests_one_refresh` asserts one refresh and the bearer both turns sent. `signout_during_refresh_not_restored`, `close_during_refresh_then_reopen` and `misuse_beside_slot_refused_before_refresh` cover the races the spec names.
- **Data policy respected.** Secrets stay at format 3 and `policy.db` at 7; `install_id` is a `settings` row. There is no migration code.
- **Android**: `NEW_TASK` on the exported return activity, which ignores its intent; `<queries>` for Custom Tabs; a deferred stop for a service not yet in the foreground.
- **Plan alignment** is good. Departures are recorded as rulings and each was checked against callers.

## Issues

### Critical

None.

### Important

**I1. A cancel during the exchange signs the user in and deletes the credential it replaces.**
- **Where:** `core/pidroid-core/src/signin/session.rs:304-314` (`end`, not the claim's owner) and `:366-410` (`run`); `ui/lib/settings/sign_in_sheet.dart:117`.
- **What:** the advisory finding is real. A cancel that finds the claim taken only closes the listener. `run` still stores the credential and publishes `Done`. `cancel_during_exchange_still_stores` asserts exactly this.
- **What the user sees:** the sheet closes only on a terminal state, so Cancel appears to do nothing, for up to the 30 s exchange timeout. Then the snackbar reads `Signed in to <provider>.` The UI is truthful; it never says "cancelled".
- **Why it matters:** the replace dialog promised the old credential goes "when sign-in succeeds". A user who cancels keeps the new sign-in and loses the old API key, which often cannot be shown again. The window is short on a good network, but a hung exchange is exactly when people press Cancel. A new `start_sign_in` and `shutdown` take the same path.
- **Conformance:** this follows spec step 5 ("its result is stored"). The spec's reason, UPCL L391, is about refresh, where dropping a sent request loses a rotated refresh token. A first exchange has no such cost.
- **Fix:** let the HTTP exchange finish, but record a cancel request on the session when `end(Cancelled | NoBrowser)` is not the owner. In `run`, skip `store_sign_in` when it is set, and publish and audit `Cancelled`. Invert `cancel_during_exchange_still_stores`, and amend spec step 5 and its Testing line with a ruling.
- **Cost of the fix:** a cancelled OpenRouter sign-in leaves an unused key on the user's account. Note it in the spec's Known gaps.

### Minor

**M1. The sheet subscribes to the sign-in only after the browser is opened.**
- **Where:** `ui/lib/settings/providers_page.dart:280-290`, `ui/lib/settings/sign_in_sheet.dart:83`, `core/pidroid-core/src/ui/signin.rs:110,220`.
- **What:** `watchSignIn` is called in the sheet's `initState`, after `openSignIn` returns. `watch_sign_in` refuses an ended id. If no frame is drawn before the activity stops, the sheet subscribes after the sign-in ended and shows `No sign-in is running with that id`, although the status reads `Signed in`.
- **Likelihood:** low; J42–J45 pass. Any early end hits the same path.
- **Fix:** subscribe in `_signIn` right after `startSignIn` and hand the stream to the sheet. Or keep the last ended session's final state readable by id.

**M2. The Custom Tab intent is not pinned to the browser that was found.**
- **Where:** `ui/android/app/src/main/java/app/pidroid/HostChannel.kt:249-250`.
- **What:** `getPackageName` is used only as a test for null. An app that handles `https://auth.openai.com` or `openrouter.ai` links would receive the authorize URL, with `state` and the challenge, in place of the browser.
- **Why it matters:** an app holding both can deliver its own account's code to the listener and sign PiDroid in to that account. Android 12 and later limit this to verified or user-enabled link handlers, hence Minor.
- **Fix:** `intent.setPackage(pkg)` on the `CustomTabsIntent` with the package returned.

**M3. A failed refresh refuses requests while the access token is still valid.**
- **Where:** `core/pidroid-core/src/signin/refresh.rs:187-192, 258-267`.
- **What:** inside the 5-minute margin, a network failure or 5xx refuses the request, and every request for the next 30 s, even though the token has minutes left. The spec asks for this.
- **Fix:** when `expires_ms > now`, send the stored token and keep the backoff for the next attempt.

**M4. A token lifetime at or under 5 minutes refreshes on every request.**
- **Where:** `refresh.rs:152-155, 187`.
- **What:** `fresh` is never true for such a token, so each request renews in turn. This is harmless at the lifetimes expected, and J44 relies on it.
- **Fix:** cap the margin at half the granted lifetime, or leave it and note it.

**M5. A local app can stall a sign-in.**
- **Where:** `signin/listener.rs:280-284` (connection cap), `:341-349` (request cap).
- **What:** 64 idle connections make the listener drop the browser's callback, and 33 requests end the sign-in. This is local denial of service only, C12 accepts the request cap, and paste still works.
- **Fix:** none needed now. An idle connection could yield its slot to a new one.

**M6. Cancel gives no feedback while exchanging.**
- **Where:** `sign_in_sheet.dart:117, 186-191`.
- **Fix:** I1's fix mostly covers it. Otherwise disable Cancel, or show `Finishing…`, in `Exchanging`.

**M7. `Agent::close` can wait up to 35 s under `boot_lock`.**
- **Where:** `core/pidroid-core/src/agent.rs:2253`.
- **What:** a stalled auth server holds shutdown, and anything else that needs `boot_lock`, for the exchange timeout plus 5 s. It is bounded and correct.
- **Fix:** none needed; a shorter refresh timeout would shrink it.

**M8. The replace dialog's text is wrong when saving a key over a sign-in.**
- **Where:** `providers_page.dart:241` (plan Decision 19).
- **What:** it says the old one is deleted "when sign-in succeeds", but the key is saved at once and no sign-in runs.
- **Fix:** an owner copy call, for example "The sign-in is removed when the key is saved."

**M9. A start that races shutdown can leave a listener bound.**
- **Where:** `core/pidroid-core/src/app.rs:952` (at HEAD), `ui/signin.rs:57-58`.
- **What:** `shutdown` calls `end_sign_in` without taking `sign_in_start`. A start already in flight can bind afterwards and hold its port until the 5-minute timeout. This is the mechanism behind Task 6's deferred "started audit can follow cancelled".
- **Fix:** take `sign_in_start` in `shutdown`, or refuse a start once shutdown began.

## Deferred-item triage

"No" means it need not be fixed before 2h closes.

| Item | Fix before close? | Note |
|---|---|---|
| Advisory: a cancel during the exchange ends Done | **Yes** | I1. Real, and it follows the spec; cheap to change. Needs a ruling because it alters spec step 5. |
| T1: duplicate oauth name in one row unchecked; header grammar; `taken_origins_shipped` count | No | Generator hygiene. `CODE_CHALLENGE_METHOD` is now used. |
| T2: expired-shape access loaded into egress | Done | `bindings_with_values` gives an empty value; test `expired_entry_has_no_egress_value`. |
| T2: entries opened twice at start and refresh; duplicated `routes.replace` | No | Cost only. |
| T2: no test for an ApiKey under a tokens-method binding | No | `Registry::new` handles it; add the test in 2i, which reworks bindings. |
| T2: stand-in `"-"` not a named const | No | |
| T3: mock relocks; doc link; `x-api-key` accepted; counter untested | No | Single flight is enforced in Rust, and the refresh test passes against the mock. |
| T4: hyper's own 431/400 lack `no-store` and are not counted; `error`/`client_id` in plain `String` | No | Neither holds a secret. |
| T5: a non-400/401 4xx loses the OAuth code | No | The reason reads `HTTP <status>`, which is true. |
| T5: request bodies copied into an un-zeroized `Vec` | No | Hygiene; reqwest copies the body anyway. |
| T5: serialise failure labelled network; weak "nothing sent" assertion; check order | No | |
| T6 owner call: Copy `the sign-in could not be stored` | No | Truthful. Owner copy review. |
| T6 owner call: a post-shutdown exchange stores without an agent restart | No | Goes away for cancels with I1's fix; otherwise correct. |
| T6: `started` audit can follow `cancelled` | No | M9. |
| T6: bind error mapping broad (EACCES reads "in use") | No | Port 1455 is unprivileged. |
| T6: odd URL forms accepted in paste; pasted URL not zeroized | No | The host must parse to 127.0.0.1 and the path is compared exactly. |
| T7: runtime drops an expired provider at the next input, untested | Done | J44 covers it. |
| T7: `on_change` does sync I/O on a core worker | No | One small file read per refresh. |
| T7: a successful refresh marks providers stale | No | A needless `setProviders`. |
| T7: `JoinError` text is not Copy | No | Reachable only if the core runtime is gone. |
| T7: a store-write failure after a refresh loses the rotated token | No | Fails closed to "Sign in again". Could still return the access token for that one request. |
| T8: weak import-hook assertion; comment placement; long line | No | |
| T9: no test of `UiSignIn` `Debug` or `From`; fake stream never ends | No | `no_token_exposure` formats `SignInStart`; `UiSignIn`'s `Debug` is 8 lines. |
| T10: `FLAG_DEBUGGABLE` as the test-hooks proxy | No | Release builds are not debuggable, and Rust only issues loopback URLs under test-hooks. |
| T10: checks `ResumedActivity`, launches from `MainActivity`; `starting` can stay true; no notification-id registry; test name | No | Traced `starting`: the next `start` resets it. |
| T11: `cancelSignIn` not `unawaited`; `host_api.g.dart` format | No | The call is sync, and `test.sh` passes. |
| T12: drive script fallbacks; J42 comment; `.first` model | No | Belongs to the journey audit already planned. |
| T13: J44 text finder; Durable backoff over 60 s; J43 alone; pending `invalid_grant` arm | No | Same. |
| T14: arch spec L395 stale; rulings "stand as written" vs Decision 18 | No | Docs; fix with I1's spec edit. |
| T14: refusal snackbar covers Send after the picker's Cancel | No | Predates 2h. |
| T14: no app-level test for the MCP connected-before-finish race; duplicated wait | No | The unit test covers the fix. |
| Product fix 5fc1069 (MCP `changed()` after a recorded page), unreviewed | No | Read here: the lock is dropped before `changed()`. |
| Owner items 1–5 | No | Owner decisions. No real sign-in has been run; see Assessment. |
| J46–J48 and J26–J28 id collisions in later drafts | No | Out of range. |

## Declined to judge

- Whether PiDroid may send `dynamic_agent_client` to OpenAI: a terms question, Owner item 1.
- Whether the real OpenAI and OpenRouter endpoints behave as the mock does: no real account is allowed (C9).
- `nonce` is sent but the `id_token` is never validated: upstream does the same, and no identity is read from it (C16).
- A model-API 401 does not expire the credential: spec Known gaps, C15.
- Only `invalid_grant` expires a sign-in; other permanent refusals retry every 30 s: spec C5 and Review focus 5.
- The 3-minute `shortService` limit, the freezer, Chrome's Local Network Access and work-profile loopback: spec Known gaps, not testable here.
- Any web page can bring PiDroid forward through `pidroid://sign-in-done`: accepted in C18.
- Sign-out does not revoke at the provider, and the OpenRouter key stays on the account: spec non-goal, stated in Copy.
- Tokens copied into un-zeroized `String`s inside egress, and whether export carries the secrets file: 2g's design.
- A process death between a refresh's send and its seal: spec Review focus 4, fails closed.
- The sign-in timeout uses a monotonic timer that stops while the process is frozen: the listener is frozen too.
- The docs excluded from the diff, and the generated frb and Pigeon code.

## Assessment

**Close after fixes.** One fix is needed before close: I1, with its test inverted and spec step 5 amended by a ruling. M1 and M2 are small and worth taking in the same wave. M3–M9 and every other deferred item can carry to 2i or the journey audit. No Critical finding. One risk remains that no review can close: the flows have only ever met the mock, so the owner's first real ChatGPT and OpenRouter sign-ins are the acceptance test (Owner item 1).

Findings: Critical 0, Important 1, Minor 9.
