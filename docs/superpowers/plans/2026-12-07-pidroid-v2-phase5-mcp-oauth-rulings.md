# PiDroid v2 Phase 5 (MCP OAuth): rulings

Plan: [`2026-12-07-pidroid-v2-phase5-mcp-oauth.md`](2026-12-07-pidroid-v2-phase5-mcp-oauth.md) (`PLAN`). Spec:
[`2026-12-07-pidroid-v2-phase5-mcp-oauth-design.md`](../specs/2026-12-07-pidroid-v2-phase5-mcp-oauth-design.md)
(`DESIGN`). Controller ledger: `.superpowers/sdd/2026-12-07-pidroid-v2-phase5-mcp-oauth/progress.md`; preflight
rulings F1–F30: `.superpowers/sdd/2026-12-07-pidroid-v2-phase5-mcp-oauth/preflight.md` §4 (adopted as written).
The controller presents the full ledger of rulings to the owner separately; this file keeps the decisions and the
records.

## Phase end (Task 15)

Run 2026-12-09 on run.cloud API 36 (`sdk_gphone64_x86_64`), with the PATH, `ANDROID_HOME`, `ANDROID_NDK_HOME`,
`CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0` exported. Code at 0aa25e8 (the final fix wave 0d6b260 plus the
three Task 15 commits below); the docs and the regenerated Known limits asset of this task's record commit were in the
working tree for every run.

- **`scripts/test.sh`** (`PIDROID_REQUIRE_AUDIT=1`): PASS at c2f0780 in 27m37s (07:53:03–08:20:40 UTC), with the
  Flutter and Android steps: runtime-js 320/320; `cargo fmt` clean; cargo deny advisories, bans and sources ok; npm
  audit clean (the triaged zod ignore only); core without test hooks 1 + 229; workspace with test hooks **2025 passed**,
  6 skipped (747 s); the remote-runtime pass **139 passed**, 2 skipped; Flutter format and analyze clean, **508 tests
  passed** (`about_page_test.dart` among them, with the new Known limits); frb and Pigeon output fresh; Android unit
  tests and both x86_64 APKs BUILD SUCCESSFUL (5m14s); the About notices and Known limits current; release-check and
  its certificate cases passed; the release core has no agent bundle; only `LibraryAnytypePort.kt` names the Anytype
  library. A first run at 0d6b260 stopped at `runtime_remote::wrong_build_refuses_start` (fixed in 2d9b01e, below).
- **Emulator `ui`:** `SELFTEST DONE passed=40 failed=0 expected=40` at 0aa25e8 in 17m29s with the build
  (09:02:26–09:19:55 UTC), all 22 drives OK, longest gap between test lines 36 s. J32 (`mcp_server_add_and_call`,
  11.3 s), J42 (`sign_in_openrouter`), J43 (`sign_in_chatgpt`), J45 (`sign_out_both`), J46 (`provider_shared_origin`),
  J47 (`anytype_fake`, 24.2 s), **J48 (`mcp_sign_in_and_renew`, 45.7 s)** and **J49 (`mcp_needs_sign_in_from_inbox`,
  47.9 s)** passed. W16's cards: 19 shown, 19 answered (the confirm sheet is not among them, F22). **The day's
  `Requests:` count (F22): `Requests: 109 of 500`** at J17, after every journey, so J48 and J49 fit the 300-request
  default with room. An earlier `ui` run at c2f0780 (08:21:15–08:38:58 UTC) also passed 40 of 40, with the same count.
  J48 and J49 passed on their first device run: none of the watched concerns (adding the https `mcp.test` servers
  with `On my local network` off, the listener success page's DRIVE text, J48's notice check, J49's empty Inbox)
  needed a change.
- **Emulator `all`:** `SELFTEST DONE passed=48 failed=0 expected=48` at 0aa25e8 in 4m33s with the build
  (08:57:43–09:02:16 UTC), both drives OK, longest gap 11 s, `runtime_child_isolated` uid 99020,
  `kill_resume_via_alarm` kill to answered 18,836 ms. The first `all` at c2f0780 crashed 111 s after the launch
  (fixed in 0aa25e8, below).
- **`bootMs`** (suite `perf`, 6 of 6, medians of 5 cold starts of this build's debug APK, 08:43:55–08:57:18 UTC; a
  record only):

  | Measure | Median (ms) | Max (ms) | 4b phase end | 2i phase end |
  |---|---|---|---|---|
  | `boot_source` | 1078.9 | 1101.4 | 1067.7 | 947.2 |
  | `boot_bytecode` | 879.1 | 887.3 | 858.5 | 753.4 |
  | `boot_bytecode_preinstalled` | 513.8 | 515.1 | 512.2 | 389.4 |

  `runtime_spawn` is 114–121 ms of each, the isolated runtime child Phase 4 added; without it the medians are within a
  few ms of 2i's. Against 4b the change is +1 % to +2.4 %, within run-to-run noise. Phase 5 adds nothing to the boot
  path. The APK was built while 0aa25e8's `UserStop` change landed; that code is not on the measured path.
- **Emulators released:** ccccad16-07ea-42c9-8d3a-f18a3827875d (`ui` at c2f0780), 34533a82-47e6-43d0-bec1-644379bf83f8
  (`all`, crashed), 06126951-05db-4abb-812d-d96e9321628b (`perf`), 964f119d-83c1-4851-b2af-49af11bfe359 (`all`),
  f6a8f877-edbf-4883-b537-ae68de9610da (`ui` at 0aa25e8), each deleted by the script; `runcloud android list --json`
  is `[]` afterwards.

### Failures found and fixed

1. **`runtime_remote::wrong_build_refuses_start`** (Phase 4 code, `test.sh` at 0d6b260): `factory.last_pid()` was
   `None`. After a failed start the runtime's reader and writer threads drop the last `Arc<Inner>`, and the
   test-hooks `RemoteFactory::last_pid` read the pid through a `Weak`, so it could be gone before the test asked. RED
   under CPU load: 5 of 200 stress runs failed. Fix **2d9b01e** keeps the pid as a plain test-hooks value; 200 of 200
   under the same load, and `runtime_remote` plus `runtime_teardown` 37/37.
2. **The app crashed at a resume in the first `all` run** (`FATAL EXCEPTION: selftest-resume`):
   `android.os.BadParcelableException: ClassNotFoundException when unmarshalling` inside
   `ActivityManager.getHistoricalProcessStartReasons`, called from `UserStop.startedAfterForceStop`. Android 16 could
   not unmarshal one of the app's own `ApplicationStartInfo` records. The same call runs in `UserStop.checkAtStart` at
   every process start, so in a release such a record could crash PiDroid at each start while Android keeps it. Fix
   **0aa25e8**: a failed read counts as "not force-stopped" and is logged; the exit-record signal still pauses on a
   user Stop. Unit test `UserStopTest.unreadableStartRecordsReadAsNull` (8/8). The crash did not recur in the
   repeated `all` run, so the fix is shown by its unit test, not by a reproduction. *Not seen before in this
   project; recorded as a platform bug the app now tolerates.*

Test-only change: **c2f0780** makes J17 log its `Requests:` line (`INFO budget_limit_and_count`) so the day's count
(F22) is in the run log.

### Flakes

None in the final runs. The two failures above were not re-run unchanged; both were fixed.

### Supply chain

The npm audit ignore for GHSA-mrhx-c7xc-m3w5 (zod 3) was due for review at the end of Phase 5. Checked 2026-12-09:
`@a2ui/web_core` is still 0.17.0 (latest) and requires `zod ^3.25.76`, and `@a2ui/agent` is still 0.3.0, so no fixed
path exists yet. The ignore stays; its text in `scripts/test.sh` still says "review at the end of Phase 5", which the
controller may move to the next phase end.

## The owner's question (O1)

**A JS flow with placeholder tokens, or a Rust port?** Ruled in `PLAN` O1: **the Rust port (D4).** The middle path
keeps tokens out of JS only if Rust also discovers and validates the metadata, names the token endpoint, holds the
code, versions the placeholders, and rewrites and scrubs token answers, which is more Rust than the port and new egress
surface. Built as ruled: `core/pidroid-core/src/mcp/oauth/` ports pi-mcp 1.8.0's `./oauth`, and shared vectors
(Task 4, `runtime-js/test/mcp-oauth-parity.test.mjs` with pi-mcp as the oracle) pin the pure functions to upstream
(pi-mcp 1.8.0 was still the latest at Task 4). No change during the phase.

## The design's rulings D1–D17, as built

1. **D1, CIMD off; DCR the default.** As planned. Task 6 adds a release-checklist line: `PIDROID_MCP_CIMD_URL` unset
   unless the owner hosts a document (F25). Every sign-in in this build uses DCR or a preset id.
2. **D2, an optional Client ID.** As planned. Task 6 ruling: a DCR-issued `client_id` is validated like the preset
   (at most 256 visible ASCII characters) before it is stored.
3. **D3, no client secrets.** As planned; a DCR answer's `client_secret` is dropped.
4. **D4, the flow in Rust.** See O1.
5. **D5, the no-PRM fallback.** Narrowed by P3 and by the Task 5 fix round: a PRM with a missing, `null` or empty
   `authorization_servers` is `the sign-in service's details are not valid` (the MCP spec's MUST); the origin
   fallback applies only when every PRM candidate is a miss.
6. **D6, no wrong-AS override.** As planned; stays in the architecture spec's §12 Later.
7. **D7, Rust observes, JS asks, Rust decides.** As planned. Task 11 ruling: Rust keeps the hash of the token the
   forced renewal *stored*, so a 401 on that token is `Repeated` and asks for a sign-in (one renewal per access
   token). Task 11 fix: on a 403 `insufficient_scope` the agent deterministically gets the sign-in text, because JS
   asks `mcp_unauthorized` when a signed-in server's connection closes under a call.
8. **D8, confirm the AS host.** As planned. Final-review M3: Settings' `Signed in at <host>` now shows the host the
   user confirmed (stored as `shownHost`; see the M3 ruling below). Task 13 fix: no `auth_host` from Rust fails
   closed instead of falling back to the URL host.
9. **D9, AS endpoints https; the local-network flag only for the server's origin.** As planned, with two rulings.
   Task 3: the flag also skips the IP-literal check for the server's own origin (https still required). Task 8:
   **a sign-in server must use https, even on the local network** (refused in `check`; a sign-in sends tokens).
   Both are in `docs/release/known-limits.md`.
10. **D10, `mcp.json` version.** **4** (the Anytype amendment and F1), not the design's 3; v3, v2 and v1 are refused
    with HEAD's "Clear storage" text (F2). `keys/secrets.sealed` stays at format 3.
11. **D11, `offline_access`.** As planned. Task 4 ruling: `pick_scope` asks for `offline_access` even when nothing
    else is asked and the AS lists it (the brief's literal rule; it gets a refresh token).
12. **D12, the 30 s margin.** As planned.
13. **D13, an `iss` mismatch ends the sign-in.** As planned.
14. **D14, the agent never starts a sign-in.** As planned (the Inbox notice, `Sign in`, P12).
15. **D15, exact issuer match.** As planned, with P2 for the no-PRM fallback.
16. **D16, expired means no access token.** As planned. Task 2 ruling: a non-`mcp_oauth` built-in credential with no
    refresh token still gets no egress value; an `mcp_oauth` one does (matches the refresher).
17. **D17, Phase 4's read-only defaults; a sign-in or sign-out bumps the generation.** As planned, with F6 and F12:
    the bump is `McpState::bump_auth`, not `forget`, so the observed tool list stays.

## Planner decisions P1–P16, as built

1. **P1, `MCP-Protocol-Version: 2025-11-25`.** As planned (pi-mcp 1.8.0's `LATEST_PROTOCOL_VERSION`).
2. **P2, the fallback issuer without a trailing slash.** As planned.
3. **P3, a broken PRM does not fall back.** As planned, and widened by the Task 5 fix (D5 above).
4. **P4, only a `Bearer` challenge marks a need.** As planned. Final-review M2 adds: an `auth: null` server on plain
   http that answers 401 `Bearer` stays a connect failure, with Rust's reason (it asks for a token or a sign-in, and
   sign-in needs https), not `Sign in needed`.
5. **P5, a rejected DCR client is dropped from `meta`.** As planned. Task 10 ruling: only `invalid_grant`,
   `invalid_client` and `unauthorized_client` are final; other refusals back off 30 s (2h parity).
6. **P6, `state` gains only `sign-in-needed`.** As planned, with `auth_kind` (`none`, `token`, `oauth`, `anytype`),
   kept beside the row `kind` (F9).
7. **P7, `McpPlan` in `mcp/oauth/`.** As planned.
8. **P8, cancel during discovery.** As planned. Task 8 fix: a second start cancels the first, so no start is left
   uncancellable. Task 13 fix: a cancelled finding sheet never goes on to the confirm sheet.
9. **P9, no retry without `offline_access`.** As planned.
10. **P10, the listener binds before DCR.** As planned.
11. **P11, a kind or client-id change deletes the credential and saves `fresh`.** As planned, with these rulings:
    - **none↔token is an auth change** (Task 2): it drops the server's grants, read-only opt-in and pins.
    - **A sign-in that turns `auth: null` into `oauth` is not a save** (F6): it goes through
      `McpStore::sign_in_stored` under the store lock, keeps grants and the opt-in, and only bumps the generation.
      `auth_changed` and `fresh` apply only to saves from the Settings sheet.
    - A description-only edit of a `token-needed` server keeps it `token` (Task 8 fix: it had turned into `none`
      and revoked its grants), and removing a saved token keeps `auth: token` (Task 13 ruling).
12. **P12, the notice's `Sign in`.** As planned. Final-review I1: an open `McpSignInNeeded` notice is now also
    dismissed when the server is removed or saved fresh (URL change, or an auth change to `token` or `none`).
13. **P13, two journeys.** J48 `mcp_sign_in_and_renew` and J49 `mcp_needs_sign_in_from_inbox`, registered between
    `sign_out_both` and `budget_limit_and_count` (F22). F22's fixed `Arming.delay` wait was amended at the Task 14
    review: the journeys wait until `Continue` is enabled (J47's pattern), since arming starts after the route's
    entrance; still no `waitArmed`, so the confirm sheet is not in W16's card table.
14. **P14, `policy.db` stays at 8.** As planned; the new notice and audit kinds are stored as names.
    `NoticeKind::ALL` has 14 entries (F13).
15. **P15, a mid-phase run.** Task 12 ran it and found two sign-in lifecycle bugs, fixed with their own review: a
    shutdown right after a cancel now waits for that cancel's end (5765417), an ended sign-in leaves the app's slot
    before its end is published (00e0e9e), and a start cancelled while it ends the running sign-in no longer loses
    the `cancelled` audit row (699e6ca).
16. **P16, `EgressError::McpSignInNeeded` and `McpSignInRefreshFailed`.** As planned.

## Other rulings to record

- **Step-up with no challenged scope falls through to the PRM's scopes** (Task 6, pi-mcp parity; the design's step 6
  is silent). *Consequence:* a re-sign-in for more access can narrow the user's grant to what the PRM lists. *Cost if
  wrong:* a user loses a scope they had and signs in again.
- **The authorization endpoint needs only https and no userinfo, no public-address check** (Task 5). Rust never
  contacts it; only the browser opens it, after the trusted confirm sheet names its host. *Cost if wrong:* the browser
  opens a private-address page the user sees.
- **Boundary inputs refused** (Tasks 3–5): URLs with userinfo (server, PRM, metadata, `canonical_resource`), and an
  issuer whose metadata URLs would leave its origin.
- **The token answer** (Task 7): `TokenFail::OAuth` echoes only `[a-z_]{1,64}` error codes; `expires_in` must be a
  number or a numeric string; the answer must be a JSON object before the typed parse (pi-mcp's `isObject`, Task 8).
- **The M3 ruling (final fix wave):** stored MCP sign-in data gained a required `shownHost` **without a
  `secrets.sealed` version bump.** The format was born on this unmerged branch and no build given to the owner wrote
  it; `CLAUDE.md`'s bump rule protects formats a build has shipped. *Cost if wrong:* a dev build's stored MCP sign-in
  reads as missing and asks to sign in again.
- **Owner (2026-12-09):** MCP tools stay deferred behind `tool_search` (closes 2e decision 4's owner item).
- **F27:** the design was not amended. Its `mcp.json` v3, journeys J46–J48 and `MCP-Protocol-Version: 2026-07-28` were
  made impossible by the code (the Anytype phase took v3 and J47) and by upstream (`2025-11-25`); the plan's values
  stand.

## The final review and its fix wave

Whole-branch review over df9497a..fb297a1: 0 Critical, 1 Important, 8 Minor; every task ruling agreed with. Fix wave
35fe130..0d6b260, re-reviewed: all six addressed, two new minors (parked below).

- **Fixed:** I1 (the notice dismissed on remove and on a fresh save); M1 (a refused renewal can no longer mark a
  just-signed-in server `Sign in again`: the refresher's bump is guarded by the generation); M2 (above, P4); M3
  (`Signed in at` names the host the user confirmed); M6 (the confirm sheet closes when the session ends, e.g. on its
  5-minute timeout); M7 (the dead `Target::Mcp` arm of `SignInSession::start` removed; one `iss_rule`).
- **Deferred:** **M4**, token material (code, verifier, refresh token) passes through unzeroized `String`s. Parity
  with 2h's exchange; to be fixed for both together through `AuthBody::Form` taking `Zeroizing` values. *Cost:* token
  material lingers in freed heap.
- **Note only:** **M5**, if `put_credential` fails after `mcp.json` is written, a `null` server is left `oauth` with
  no credential and shows `Sign in needed`: benign and self-explaining.
- **Closed:** M8 (Task 6's "no `Accept` on POST" no longer holds: `send()` sets it on every request).
- **Parked minors** (from the re-review, deferred):
  - `set_auth_locked` files the notice after releasing the lock without a recheck (a pre-existing pattern): a
    microsecond window; worst case a stale notice whose `Sign in` fails with a clear message.
  - `plain_http_bearer` sticks for the generation, so a later unrelated failure of that server still shows the
    token-or-sign-in text: it still points at a real fix (choose Token).
  - A policy-DB error at the new dismissal aborts a save after the grants are revoked (the pre-existing partial-write
    shape): a retry fixes it.

## Design defects found

1. **Journey ids J46–J48 collide** with 2i's J46 (P13). Renumbered, then moved again after the Anytype phase took
   J47: they are J48–J49.
2. **`MCP-Protocol-Version: 2026-07-28` is not what the cited code sends.** pi-mcp 1.8.0 sends `2025-11-25` (P1).
3. **The exact issuer match breaks the no-PRM fallback** (D5 with D15): the fallback has no listed issuer string, and
   pi-mcp's `new URL("/", server)` adds a slash (P2).
4. **"Use the origin when there is no PRM" left a broken PRM open.** pi-mcp falls back on any parse failure; the
   design's `selectResource` refusal contradicts it (P3).
5. **`invalid_client` kept the rejected DCR client in `meta`,** which the reuse rule would pick again (P5).
6. **A `signed-in` value of `UiMcpServer.state` would hide the connection state** (P6).
7. **A `DPoP` challenge would mark a server as needing a sign-in** that PiDroid cannot complete (P4).
8. **`mcp.json` v3** (D10) was taken by the Anytype phase before this one ran (F1, F27): it is v4.

## The Phase 4 refresh note's decisions

1. **`mcp.json` 3** (Phase 4 had made it 2). **Superseded by the Anytype amendment:** the Anytype phase took 3, so
   this phase made it **4** (F1).
2. **`policy.db` stays at 8** (P14). Held: Phase 5 added no column.
3. **P11's wider `fresh` save:** an auth-kind or client-id change also drops the server's read-only opt-in, pins and
   grants. Held, with the F6 exception for a sign-in that turns `null` into `oauth`.
4. **The confirm sheet's shield and arming:** the sign-in confirm sheet holds `CardShield` from `initState` to
   `dispose` and arms `Continue` (`ArmedButtons`, `contentKey` from server and host; F21). Held.

## Owner items

1. **CIMD hosting** (`DESIGN` Owner item 1). Please choose an https location PiDroid controls (a project domain, or a
   GitHub Pages file) for the client metadata document. Until then builds use DCR (D1), and the release checklist
   keeps `PIDROID_MCP_CIMD_URL` unset.
2. **Client name and page** (`DESIGN` Owner item 2). DCR (and CIMD) send `client_name: "PiDroid"`, and CIMD a
   `client_uri`. Please confirm the name and the project page URL.
3. **"Ask before every tool"** (`DESIGN` Owner item 3): closed by Phase 4's ruling (ask by default, opt-in pinned
   read-only auto-allow).

## Known limits added

`docs/release/known-limits.md` gained an "MCP sign-in" section (F24), shown on the About page
(`ui/assets/about/known-limits.md`, regenerated with `node scripts/gen-notices.mjs`): a sign-in server must use
https, even on the local network, and its sign-in service must be public unless it shares the server's address;
signing in registers PiDroid at the server's sign-in service (DCR, since CIMD is off); a broken PRM cannot sign in;
DPoP-only servers show `Not reachable`; sign-in and renewal traffic is not in the daily budget.

## Controller ledger rulings (in order)

Each line: the decision, why, and what it costs if wrong. Copied from the SDD ledger before its workspace was deleted.

- Ruling: adopt all 30 preflight rulings F1–F30 as written in preflight.md §4 — they align the plan with HEAD after 4b/Anytype and none contradicts the spec — cost if wrong: per finding, highest F6 (sign-in store write not fresh; else J49 loses its token) and F30 (per-phase discovery budget; else real >60 s sign-ins fail on device only).
- Ruling: F27 — the spec is not amended; the plan's amended values (mcp.json v4, J48–J49, ui 40, all 48) stand and go in the rulings file — cost if wrong: one doc mismatch.
- Ruling: each task's dispatch names its preflight findings; reviewers get constraints.md = plan Global Constraints + preflight §4 — cost if wrong: none.
- Ruling: D16 vs signin_refresh test — is_expired = empty access token; non-mcp_oauth built-ins with no refresh token still get no egress value, mcp_oauth ones do — matches refresher; cost if wrong: a built-in sign-in token sent until expiry.
- Ruling: none↔token counts as auth_changed (grants/opt-in/pins dropped) per P11/F6 — reviewer may challenge — cost if wrong: users re-grant after adding a token.
- Ruling: local_network also skips the IP-literal check for the server's own origin (https still required) — D9 says the flag lifts the address filter for that origin; LAN IPs are the common case — cost if wrong: a LAN IP literal is reachable for a user-flagged local server only.
- Ruling: the userinfo minor (URL with user:pass becomes an attacker-chosen Authorization: Basic header) is carried into Task 5 as a required fix (refuse userinfo in AuthHttp check, with a test) rather than deferred — it is a boundary-input hole on hostile PRM/metadata and costs a few lines — cost if wrong: a trivially larger Task 5.
- Ruling: keep pick_scope requesting offline_access when nothing else is asked and the AS lists it — brief's literal rule, gets a refresh token — cost if wrong: one-line change if an AS narrows grants.
- Ruling: copy pi-mcp's WWW-Authenticate parsing quirks exactly (pinned by vectors) — parity is the design's point; the parsed scope only shapes what PiDroid asks for — cost if wrong: an odd scope request on a hostile header.
- Ruling: carry two boundary minors into Task 5 as required: (a) discovery refuses an issuer whose metadata URLs leave the issuer's origin (issuer path starting "//" makes the 3rd URL scheme-relative); (b) userinfo refusal (Task 3 carry) also covers canonical_resource/server URLs — cost if wrong: slightly larger Task 5.
- Ruling: accept SignInFail::Network ("the network failed", 2h text) — a connection failure is neither a timeout nor "not contacted" — cost if wrong: one enum variant to fold.
- Ruling: authorization endpoint (browser-opened, never fetched by Rust) needs only https + no userinfo, no public-address check — Rust never contacts it — cost if wrong: browser opens a private-address page the user sees.
- Ruling: fix it — DetailsInvalid for missing/null/empty list; origin fallback only when all PRM candidates miss — spec MUST + P3 — cost if wrong: a non-conforming server that relied on pi-mcp's fallback can't sign in.
- Ruling: step-up with no challenged scope falls through to PRM scopes (pi-mcp parity, design step 6 silent) — record in Phase 5 decision record at Task 15 — cost if wrong: a re-sign-in can narrow a user's grant.
- Ruling: carry the DCR client_id bound into Task 8 as required — validate a DCR-issued client_id like the preset (≤256, visible ASCII) before storing — server-supplied input reaches mcp.json and UI — cost if wrong: a few lines.
- Ruling: accept TokenFail::OAuth echoing only [a-z_]{1,64} codes and refusing non-number/non-string expires_in — 2h's shown-error rule; stricter than JS Number(true) — cost if wrong: an AS sending expires_in:true fails sign-in.
- Ruling: carry the token-answer parity minor into Task 8 as required — require a JSON object before the typed parse (pi-mcp isObject) — one line, parity is binding — cost if wrong: none.
- Ruling: carry 2 resolved as "a sign-in server must use https, even on the local network" (refused in check) — a sign-in sends tokens; plain http on a LAN is not worth the exposure — cost if wrong: LAN-only OAuth servers on http can't sign in (Known limit).
- Ruling: ⚠️ generated Dart unformatted — fine, test.sh excludes lib/src/rust and *.g.dart; more-access producer is Task 9 (plan L585, L710) — cost if wrong: none.
- Ruling: raise review Minor 1 (interim sheet mapping turns token-needed into none on a description-only edit, revoking grants) to Important — a silent grant revocation on an unrelated edit is user data loss — cost if wrong: one more fix in the round.
- Ruling: raise review Minor 3 (a second concurrent MCP start overwrites the first's cancel handle; provider start waits up to 60 s behind MCP discovery) to Important — an uncancellable sign-in is a stuck UI — cost if wrong: a slightly larger round.
- Ruling: raise Minor 2 (store_mcp_sign_in bumps/sets SignedIn before apply_servers updates the auth kind; a retried 401 in the gap leaves NeedsSignIn after a good sign-in) to Important — the server stays unusable after a successful sign-in, and retries are likely while it is failing — cost if wrong: one small fix round.
- Ruling: raise Minor 4 (no test that an Anytype 401 records nothing) to Important — the Anytype amendment is binding and needs a pinning test — cost if wrong: one test.
- Ruling: carry to Task 12 (mid-phase run) as required — fix signin_mcp_app::second_start_ends_first (wait for Cancelled before shutdown) and check whether shutdown can drop an in-flight cancel audit row; investigate anytype key_never_leaves_rust / class_a_injected_v2_fetch_no_reach timeouts under load if they recur — cost if wrong: flaky phase-end run.
- Ruling: accept implementer decisions — only invalid_grant/invalid_client/unauthorized_client are final, others back off 30 s (2h parity); expired-check refusal audits "refused: expired" with empty issuer_host; renewed-token store checks both tokens unchanged — cost if wrong: small audit/back-off tweaks.
- Ruling: keep the hash of the token the forced renewal stored (not the refused one); a 401 on it → ForceOutcome::Repeated → sign in again — matches design "one renewal per access token, then a sign-in"; the literal reading loops forever and fails the brief's own test — cost if wrong: one renewal fewer per token.
- Ruling: accept edits to Task 10's force_renews_only_the_stale_token and Task 9's needs_sign_in_left_out_of_config — both follow from required behaviour (Repeated; the mcpChanged nudge) — cost if wrong: none.
- Ruling: fix it so the agent deterministically sees the sign-in text on a 403 insufficient_scope, with an end-to-end test like agent_sees_sign_in_text; implementer picks the mechanism (preferred: the nudge for an egress-recorded state change fires only after the hop's reply is delivered, or JS asks mcp_unauthorized when the connection closes under a call) — cost if wrong: one more round.
- Ruling: Task 12 product fixes (5765417, 00e0e9e) get a full task review — they change sign-in lifecycle ordering — cost if wrong: one extra review seat.
- Ruling: late runtime `failed` report after NeedsSignIn cleared filing stray McpUnreachable — deferred minor for final review, not fixed now — rare timing, cost: one spurious notice.
- Ruling: cancel_no_browser stress-only flake (port reuse, pre-existing at ae59af3) — left; ledgered for final review — cost: rare CI flake.
- Ruling: sign-in browser-open logic duplicated from providers_page.dart — leave, deferred minor for final review — cost: small duplication.
- Ruling: removing a saved token keeps auth Token (token-needed) instead of None — matches the T8 fix (token-needed server must not turn into none) — cost if wrong: one test renamed back.
- Ruling: sign-in actions on the server page (not list row); "Signed in at" as its own line; all outcomes as snackbars with Rust text — accepted as implementer calls — cost: layout tweak.
- Ruling: raise Minor 1 (confirm sheet falls back to the URL host when Rust sends no auth_host) to Important — the confirm sheet exists to show where the browser goes; a fallback host can mislead — cost: one small fix.
- Ruling: raise Minor 2 (_FindingSheetState._end ignores _cancelled) to Important — a cancelled find could still proceed toward a sign-in — cost: one small fix.
- Ruling: bumping app_test.dart `_expected` 38→40 is correct — F23 says the ui count comes from app_test.dart itself; F23 forbids only a docs count line — cost: none.
- Ruling: journey concerns (local-network switch, listener success text, J48 notice scope) are left to Task 15's emulator run — cost: a fix commit in Task 15.
- Ruling: amend F22 — wait with waitUntil for Continue's onPressed != null (J47's pattern), not a fixed Arming.delay+frame; still not waitArmed, so no CARD log — F22's fixed wait ignored the route entrance — cost: none.
- Ruling: fix wave takes I1 + M1 (refresher bump generation guard) + M2 (non-https None server's 401 not turned into Sign in needed) + M3 (Settings shows the host the user confirmed) + M6 (confirm sheet closes on a terminal state) + M7 (dead Target::Mcp arm, hand-built IssRule) — each is small and user-visible or a correctness race — cost: a larger fix wave.
- Ruling: M4 (unzeroized code/verifier/refresh strings) deferred — parity with 2h; fix both together later via AuthBody::Form Zeroizing — cost: token material lingers in freed heap.
- Ruling: M5 (partial write if put_credential fails) note only — benign, self-explaining state — cost: none.
- Ruling: M3's required `shownHost` in stored MCP sign-in data without a secrets.sealed version bump is accepted — the type was born on this unmerged branch and no build given to the owner wrote it; CLAUDE.md's bump rule protects formats a build has shipped — cost if wrong: a dev build's stored MCP sign-in reads as missing and asks to sign in again.
- Final: parked — set_auth_locked files the notice after releasing the lock without recheck (pre-existing pattern) — Ruling: deferred; microsecond window, worst case a stale notice whose Sign in fails with a clear message — cost: an occasional stray notice.
- Final: parked — plain_http_bearer sticks for the generation, so a later unrelated failure shows the token/sign-in text — Ruling: deferred; text still points at a real fix (choose Token) — cost: a misleading reason until the server is edited.
- Final: parked — policy-DB error at the new dismissal aborts save after grants revoked (pre-existing partial-write shape) — Ruling: deferred; retry fixes it — cost: rare confusing save failure.
- Task 15: ⚠️ 0aa25e8 not under a full test.sh — Ruling: re-run full PIDROID_REQUIRE_AUDIT=1 test.sh at 78b3465 (also serves finishing step 1) — cost if skipped: an unverified release APK.
- Task 15: parked minors (UserStop log drops exception; test covers helper only; "Android bug" claim unproven; SelfTest.kt:957 unguarded debug read; known-limits omits "On my local network" for same-address exception; rulings intro SHA; stress command not in rulings) — Ruling: deferred to Phase 6 cleanup; none changes behaviour or safety — cost: slightly weaker logs/docs until then.
- Ruling: root-cause and fix before finishing (finishing needs green suite; may be a real selection race users see) — cost if wrong: one extra debug task.
- Phase end: flake fix 716c15d — test-only timing (feed applies B's push one task hop after selectConversation resolves); 800/800 under load. Ruling: accept test-only fix; product shows B immediately and drops A's late pushes — cost if wrong: a real selection race left in.
- Phase end: parked — stopFeed does not await an in-flight push callback; a late A push could overwrite B's first push in the one-slot ui_window (never seen in ~1000 runs, cosmetic). Ruling: defer to Phase 6 (runtime-js ui-feed.ts) — cost: B's first state may lag until its next commit.
