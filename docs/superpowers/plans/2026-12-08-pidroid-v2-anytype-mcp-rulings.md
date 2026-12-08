# PiDroid v2 Anytype phase: rulings

Plan: [`2026-12-08-pidroid-v2-anytype-mcp.md`](2026-12-08-pidroid-v2-anytype-mcp.md) (`PLAN`). Spec:
[`2026-12-08-pidroid-v2-anytype-mcp-design.md`](../specs/2026-12-08-pidroid-v2-anytype-mcp-design.md) (`DESIGN`).
Controller ledger: `.superpowers/sdd/2026-12-08-pidroid-v2-anytype-mcp/progress.md`; preflight rulings F1–F19:
`.superpowers/sdd/2026-12-08-pidroid-v2-anytype-mcp/preflight.md`.

## Phase-end run (Task 10)

All at `a5ad50a` (Task 9's commit; this task changed no code), 2026-12-08, with the PATH, `ANDROID_HOME`,
`ANDROID_NDK_HOME`, `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0` exported and `PIDROID_REQUIRE_AUDIT=1`.
No run failed, so no fix commit was needed.

- **`scripts/test.sh`:** PASS in about 30 minutes (12:42–13:12 UTC), with the Flutter and Android steps run.
  runtime-js 305/305; `cargo fmt` clean; cargo deny advisories, bans and sources ok; npm audit clean (the triaged zod
  ignore only); core without test hooks 1 + 223 passed; workspace with test hooks **1799 passed**, 4 skipped; the
  remote-runtime pass of the agent and adversarial suites **98 passed**, 1 skipped; Flutter format and analyze clean,
  **461 tests passed**; frb and Pigeon output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL; the
  symbol and strip checks passed, including Task 7's: release manifest `BIND` 1, `APPROVE` 0, debug `BIND` 2; only
  `LibraryAnytypePort.kt` names the library; the release core has no Anytype test pin.
- **Emulator `all`** (run.cloud API 36, emulator `9f26bc7f`): `SELFTEST DONE passed=48 failed=0 expected=48` in
  4m55s with the build.
- **Emulator `ui`** (emulator `98ba15e0`): `SELFTEST DONE passed=38 failed=0 expected=38` in 15m59s with the build,
  all 20 drives OK. J47 `anytype_fake` passed in 24.4 s; after the port move its next call logged the raw
  `harness error Network: ... Connection refused (os error 111)` (Known limit, and a final-review item).
- Every emulator started was deleted; `runcloud android list --json` is `[]`.

## The real Anytype, agent-driven (Task 10 Step 2)

**Ran; not blocked.** 2026-12-08, run.cloud API 36 (`sdk_gphone64_x86_64`), emulator `7628de30`, about 5 minutes.

- **The APK:** the cached `/root/.cache/pidroid-anytype/anytype.apk` (F19; no download), version `0.50.4-garyp.3`
  (versionCode 500400003), minSdk 26, native code `x86_64` only. `apksigner verify --print-certs`: one V2 signer,
  SHA-256 `d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289`, the pin. Pushed with `runcloud asset
  push` and installed with MCP `install_app`. PiDroid was the plain x86_64 debug APK the `all` run had just built and
  pushed (`--install-asset`).
- **Account:** network mode set to **Local-only** before onboarding, "I am new here", the key not revealed, the email
  screen skipped, both survey screens skipped. Heart started on x86_64 with no crash (`DESIGN` Risk 5 did not occur).
  The generated account name only, no email.
- **Add Anytype → approval:** the picker `Choose the Anytype app` listed two trusted packages, the fork and
  `app.pidroid.debug` (the debug APK's own in-APK fake bridge, trusted through the test-hooks pin; release builds have
  only the fork). After choosing the fork the row said `Anytype has not allowed PiDroid yet.` (the real bridge's
  `APPROVAL_REQUIRED`). `Allow PiDroid in Anytype` opened Anytype's consent sheet ("Allow PiDroid debug to access
  Anytype?", account, package and certificate prefix, Access `Read and change` / `Read only`, Spaces `All spaces`;
  the sheet is `FLAG_SECURE`, so screenshots are black and only the accessibility tree shows it). `Allow` with
  read and change, all spaces → `Connected · 8 tools` at once.
- **The real `tools/list`** (small tier, from the server page and `tool_search`, "Loaded 8 tools"), in order:
  `spaces`, `find`, `read`, `describe`, `create`, `set_properties`, `add_blocks`, `edit_text`, plus the server's
  instructions text.
- **`readOnlyHint`:** **`spaces`, `find`, `read` and `describe`** carry it (the page showed "Asks first (the server
  marks it read-only)", then "Runs without asking" after the opt-in). `create`, `set_properties`, `add_blocks` and
  `edit_text` carry none ("Asks first"). So the opt-in has tools to cover; the "no read-only tools" Known limit does
  not apply, and `DESIGN` Owner item 3c is already met by this build.
- **Calls** (a conversation on the mock model, `pidroid-call:` markers, opt-in on):
  - `tool_search {"query":"anytype"}` → loaded the 8 tools;
  - `mcp__anytype__spaces {}` → `Get Started — 2cr74m`, no card;
  - `mcp__anytype__create {"space":"2cr74m","type":"page","name":"PiDroid check 2026-12-08"}` → a card (Once,
    1 hour, Always, Deny, Allow), `Allow` → `created bafyrei… (Page) — handle 1`;
  - `mcp__anytype__find {"space":"2cr74m","query":"PiDroid check"}` → `1. PiDroid check 2026-12-08 (Page)
    2. Lists (Page)`, no card;
  - `mcp__anytype__read {"object":"1"}` → the page's JSON with `"Name":"PiDroid check 2026-12-08"`, no card.
- **Revoke:** `Manage in Anytype` opened Anytype's Connected apps ("PiDroid debug · Read and change · All spaces"),
  `Revoke` → "No connected apps". PiDroid's page still said `Connected · 8 tools` (no listener-close signal: as
  designed). The next `find` failed with **`harness error MCP connection closed`** (the raw transport text, not the
  "Anytype is not connected" Copy); the Inbox then showed **`Anytype needs approval` / `Anytype needs your approval
  again. Open Settings → MCP servers.`**, and the MCP servers row said `Anytype has not allowed PiDroid yet.`
  (`approval-needed`).
- **Typing note (rig, not product):** the emulator's keyboard capitalized a leading `pidroid-call:` and dropped
  characters when typing right after a send; prefixing `Run ` and checking the field before `Send` avoided both.
- The emulator was deleted; `runcloud android list --json` is `[]`.

## The library's own unit tests (Decision 4)

**Still blocked** (2026-12-08, one retry with `scripts/anytype-client.sh --force`, as ruled). The build and publish
succeeded (`~/.cache/pidroid-anytype/m2`, commit `5cb15275`), but `:api-bridge-client:testDebugUnitTest` failed to
download Robolectric's `org.robolectric:nativeruntime-dist-compat:1.0.20` jar: `Could not GET
'https://repo.maven.apache.org/maven2/org/robolectric/nativeruntime-dist-compat/1.0.20/nativeruntime-dist-compat-1.0.20.jar'
... Received status code 429 from server: Too Many Requests`. The script reported `tests: did not run: dependencies
could not be downloaded`. Upstream's `AnytypeBridgeTest` and `ToolManifestTest` therefore have never run in this
environment; the real-Anytype run above exercised the library end to end (find, approval, connect, loss). Owner
item: run `scripts/anytype-client.sh --force` once on a machine that can reach Maven Central.

## GitHub Packages and the fallback repository (Decision 2, preflight F6)

- **Did GitHub Packages serve the artifact?** No. Task 1 (2026-12-08) asked `maven.pkg.github.com` for the package's
  POM from the cloud session: it answered **404** ("package does not exist"), not 401, because the library is not
  published yet. With `-Ppidroid.anytypeGithubPackages=true` Gradle fell through to the local repository and the build
  succeeded.
- **Can the fallback repository go?** No. The local repository (`~/.cache/pidroid-anytype/m2`, built by
  `scripts/anytype-client.sh`) stays until the owner publishes the library (owner answer, 2026-12-08: "the library stays
  built locally until it is published"). GitHub Packages is declared only with `gpr.key`/`gpr.user`, `GITHUB_TOKEN`, or
  `-Ppidroid.anytypeGithubPackages=true` (F6); the CA-bundle heuristic of the original Decision 2 was not added.

## Decisions 1–16, as built

Each line names the plan's decision and what changed while building it, if anything.

1. **Library from `scripts/anytype-client.sh`.** As planned. Task 1 round 1 made the publish atomic (staged in scratch,
   moved into the repository when complete) and made `--if-missing` require the AAR, POM and module file.
2. **GitHub Packages without credentials.** Narrowed by preflight F6 (above): declared only with a credential or the
   property, never from the CA bundle alone.
3. **`androidx.core:core:1.19.1` in the scratch build.** As planned.
4. **The library's unit tests.** The script runs them unless `--skip-tests`; it tells "tests FAILED" from "did not
   run" (Task 1 round 1). AGP 9 has no release unit-test variant, so the task is `testDebugUnitTest` (accepted). The
   outcome is in "The library's own unit tests" above.
5. **A watch binding, not `linkToDeath`.** As planned. Task 7: one watch per binding; a watch that cannot bind is
   logged and watches nothing (no synthetic loss, which would loop reconnects).
6. **Which pin a connect uses.** As planned (a fresh `anytypeFind` before each bind that starts from no binding).
7. **The test-hooks pin from PiDroid's own certificate.** As planned; with F12 (`Core.kt` sends `anytypeTestPin` only
   when non-null; the field is `#[cfg(feature = "test-hooks")]`).
8. **`FakeAnytypeHost` in `CORE/tests/common/anytype.rs`.** As planned.
9. **Timeouts 55 s / 5 s.** As planned. Consequence ruled in Task 3 (owner item below): a new connect waits out a
   hung older one, up to 55 s.
10. **Rust writes the state line.** As planned. `ready`'s Rust line is `Connected`; Flutter shows
    `Connected · N tools` (Task 8).
11. **Old-port memory, `CapabilityDenied` with no card, 3xx refused.** As planned, widened in Task 5: every loopback
    form of the port (`127.0.0.1`, `localhost`, `0.0.0.0`, `[::1]`, IPv4-mapped, a pinned IP) is gated, declared
    `net` requests too, and a manual redirect mode is refused like follow mode.
12. **Cooldown by a Flutter `Stopwatch`.** As planned, narrowed in Task 8 (ruled): the Cooldown text shows only for a
    fast *refusal*; a fast approval is success.
13. **Settings actions with no agent.** As planned, extended in Task 3: when not attached, every result unbinds, not
    only OK.
14. **No J47-only emulator run.** As planned; J47 ran in the phase-end `ui` run. Task 9 added the opt-in
    `UI_ONLY` / `PIDROID_ONLY` single-journey switch (ruled; defaults unchanged).
15. **The release-manifest checks in `scripts/test.sh`.** As planned (Task 7). The notes for the fuller check and the
    notices went to the Phase 4b plan, Tasks 1 and 2 (old P4 Tasks 13 and 14; preflight F8).
16. **No bridge changes assumed.** As planned; the residuals are in `docs/release/known-limits.md`.

## Ledger rulings, in order (from `progress.md`)

Each is the controller's ruling as recorded, with its cost if wrong.

1. **Adopt every proposed ruling in `preflight.md`** (F1–F19). F6 note: the session proxy lists `maven.pkg.github.com`
   among injected-credential hosts and an unauthenticated probe returned "package does not exist" (not 401), so Task 1
   records the cloud result once; declaring the repo stays gated per F6. *Cost if wrong:* cloud builds use the local
   repo.
2. **Split Task 1** (the owner asked to start it while Phase 4 wrapped up, 2026-12-08): part A (the script, the
   library build, the Gradle wiring) at once; part B (`scripts/test.sh` and `emulator-selftest.sh` hooks) after Phase 4
   Task 12 committed; waiting findings F5, F8, F9, F13, F14 re-checked before Tasks 4, 5, 9 and 10. *Cost if wrong:* a
   merge fix in part B.
3. **The library's own unit tests stay unrun for now** (Maven Central 429 ×4 on Robolectric's nativeruntime). They are
   upstream's tests of upstream code; PiDroid's Tasks 7, 9 and 10 test the integration; retry
   `scripts/anytype-client.sh --force` at phase end. *Cost if wrong:* an upstream bug surfaces in PiDroid's own tests
   instead.
4. **Task 1 review, round 1:** stage the publish in scratch and move it into the repository when complete (or a
   completion marker written last); distinguish "tests failed" from "did not run". *Cost if wrong:* none recorded (a
   half-published artifact accepted by `--if-missing`, the defect it fixed).
5. **F9:** Task 10 takes the `ui` count from the Phase 4 end record (37 + this phase's journeys = 38) and `all` from
   it (48). *Cost if wrong:* a wrong count in the plan text.
6. **The owner's test APK** (owner, 2026-12-08: build an APK for the owner when the phase is done): an arm64-v8a
   release-config APK signed with the debug key; the owner then narrowed it to arm64 only. *Cost if wrong:* one rebuild.
7. **Task 3 minors:** carry Minor 2 (attach joining an unattached connect loses retry state) into Task 4; carry Minor 1
   (`hop_failed` not tied to the key and port it hit) into Task 5; accept Minor 4 (a new connect waits out a hung
   older one, up to 55 s) as an owner decision, so two binds are never in flight. *Cost if wrong:* up to 55 s delay
   after a settings change during a hung bind.
8. **Task 4, round 1:** fix I1 (drop the key on leaving `Ready` for any non-`Ready` state) plus M1 (serialize notice
   add and dismiss), M2 (send `endpoint_changed` unconditionally after first boot) and M3 (`debug_assert` that the
   Anytype link and MCP share one `McpState`); M4 and M5 to the final review. *Cost if wrong:* a slightly larger round.
9. **Task 5: the remote-runtime flakes are not parked.** They came from Task 4/5 code and would fail the phase-end
   runs, so they were diagnosed (systematic debugging) before Task 6. *Cost if wrong:* one extra round.
10. **Task 5 review:** accept the implementer's Decision 5 (a failing `check_port` code returns the new state's line,
    within the Copy template) — *cost if wrong:* a copy tweak; round 1 fixes I1 (`reaches()` missed `0.0.0.0` and
    IPv4-mapped literals) plus Minors 1–5 and the flakes (3 product bugs, 3 rig waits) — *cost if wrong:* a longer
    round.
11. **Task 8:** accept Decision 1 (the Cooldown text only for a fast refusal) — *cost if wrong:* one copy condition;
    accept "Add Anytype" as a top-of-list button, shown to the owner as a placement item.
12. **Task 9:** keep `UI_ONLY` / `PIDROID_ONLY` (opt-in single-journey runs; defaults unchanged; useful for later
    phases). *Cost if wrong:* two small reverts.
13. **Task 10** (this task) follows F8 (notes into the Phase 4b plan), F9 (`all` 48, `ui` 38) and F19 (use the cached
    Anytype APK and verify its certificate; the download is only the fallback).
14. **Final review** (with fixes): one fix wave for I1 (a)–(c), I2, M1, M2, M4, M5 and M6, all small and in this
    phase's code; M3 (pre-existing, broad) and the reviewer's "can wait" items are recorded in "Deferred items and
    their rulings", some as Phase 4b carries. *Cost if wrong:* one more round in Phase 4b.

## Deferred items and their rulings

Everything a task review or the ledger sent "→ final review", with the final whole-branch review's triage
(`.superpowers/sdd/2026-12-08-pidroid-v2-anytype-mcp/final-review.md`, at `f1b077b`) and the ruling taken after it
(ledger: one fix wave for I1, I2, M1, M2, M4, M5 and M6; M3 and the "can wait" items carry into Phase 4b). **Fixed
(fix wave)** means fixed in the fix wave after `f1b077b`; **Phase 4b carry** means Phase 4b picks it up; **Can wait**
means no phase is committed to it; **Closed** needs nothing.

| Item (where it came from) | Ruling | Why |
|---|---|---|
| Raw transport text ("Connection refused", "MCP connection closed", a 401) reaches the agent after a revoke, port move or lost listener (Task 9 concern, Task 10 review; final review I1) | **Fixed (fix wave)**: egress refuses a refused/reset or 401 Anytype hop with the link's Copy; mcp-http ends a call on a removed Anytype connection with the same Copy; tests and J47 assert the text. The window while the server is unlisted (a new call names a tool the agent no longer has) stays a Known limit | Spec Copy "Agent, not connected"; hit on every revoke and port move |
| `RULINGS` lacks the deferred list (Task 10 review Minor 2; final review I2) | **Fixed (fix wave)**: this table | A durable record in the merged tree |
| FlightGuard clears a newer flight of the same generation (Task 5; final review M1) | **Fixed (fix wave)**: the guard names its flight by its channel; test `flight_guard_clears_only_its_own_flight` | Single flight; no key leak |
| The port-check connect runs on the caller's (egress's) runtime (final review M2) | **Fixed (fix wave)**: spawned on the attached runtime; test `port_check_connect_outlives_the_callers_runtime` | A runtime rebuild could leave an untracked binding |
| Plain, un-zeroized clones of every secret on most hops, now the Anytype key too (`egress/mod.rs` `filtered`; final review M3, pre-existing) | **Phase 4b carry** | Hardening of the "memory-only, zeroized" story; the key never leaves Rust |
| An approval with no agent running reads "Not connected" (Decision 13; final review M4) | **Fixed (fix wave)**: "Allowed. PiDroid connects when a conversation starts." with no failure styling | A success must not read as a failure |
| Stale cooldown line (Task 8 Minor 2; final review M5) | **Fixed (fix wave)**: the line goes once the state changes | UX |
| `scripts/test.sh`'s Anytype checks can exit silently or pass vacuously (Task 7; final review M6) | **Fixed (fix wave)**: explicit `FAIL` guards | Phase 4b Task 1 absorbs these checks in its fuller manifest check |
| Hard-coded `build-tools/37.0.0` in test.sh (Task 7) | **Fixed (fix wave)**, with M6: read from `app/build.gradle.kts` | Harmless before |
| Task 9 Minor 2: J47's post-rotate step asserted nothing | **Fixed (fix wave)**, with I1: it asserts the Copy | How I1 is proven on a device |
| Status reset ignores description and header edits (`mcp/mod.rs`, Task 5) | Can wait | Display only: a stale "connected" until the runtime reports again |
| A collided Http server stays in `mcp_config` (`mcp/host.rs`, Task 5 Minor 6) | Can wait | Egress refuses its every hop and its row shows the Collision Copy; skipping it in `config_fn` is a later tidy-up |
| A "local network" server whose hostname resolves to loopback reaches Anytype's socket (Task 5, pre-existing) | Can wait; the Known limit stands | Keyless hop, Anytype answers 401/403; later hardening: check `lan_client`'s resolved addresses with `reaches_socket` |
| `cargo fmt` skips `frb_hidden!` modules, so test.sh's fmt check misses them (Task 4) | **Phase 4b carry** (its CI work) | Style only |
| Optional pin check before the APPROVE launch (Task 7) | **Phase 4b carry** (hardening) | Needs an uninstall plus a same-name impostor between a connect and the tap; the impostor never gets the key |
| Task 7: a failed connect keeps the `Bound` entry (comment) | Can wait | Harmless |
| Task 1: `.new-*` nesting, the "timed out" grep, an interrupted copy, dir mode 0700 | Can wait | Dev script; failures are visible and re-runnable |
| The library's own unit tests unrun (Maven Central 429) | Can wait (owner item 7) | Upstream tests; the real-fork run exercised the library |
| Task 2: refusal texts not asserted; no tests for two refusals; duplicated pin setup; the package-change leg lacks a re-assert | Can wait | Test precision only |
| Task 2: `host.rs` import not rustfmt'd | Closed | Formatted in Task 4's style commit |
| Task 3 Minor 3: sealed values not zeroized on replace | **Phase 4b carry**, with M3 | Pre-existing; hardening |
| Task 3 Minor 5: `decode_found` accepts duplicates and a package in both lists | Can wait | Trusted wins in `run_connect`; harmless |
| Task 3 Minor 6: fmt diff noise | Closed | Already in the history |
| Task 4 M4: a 6.5 s real sleep in `idle_close_during_backoff_unbinds` | Can wait | Suite speed only |
| Task 4 M5: `endpoint_changed` bypasses `with_runtime` | Can wait | A poisoned runtime is recovered by the next call or the death watch |
| Task 5: `CpuBudgetExceeded` once under overload (debug) | Can wait; track | Not seen in 15 runs or at phase end |
| Task 6: optional `kind`/`sessionScoped`/`install`; no assert that the next call opens a new session | Can wait | Defaults are safe (`=== true`) |
| Task 8: empty-package guard; no retry after a failed auto-save; the untestable 1 s boundary | Can wait | UX polish |
| Task 10 review Minor 5: stale Decision 2 and 15 text in the plan body | **Fixed (fix wave)**: the plan body now says what was built and points here | `RULINGS` had the correct text |

## The owner's answers (2026-12-08)

- The library's license (Any Source Available License 1.0) is fine for PiDroid (`DESIGN` A1a).
- Pin only the fork's certificate, as one build constant, so an official certificate can be added later.
- Build against the bridge as it is today; nothing depends on `DESIGN` Owner item 3.
- The library stays built locally until it is published.
- The phase-end APK for the owner is arm64 only.
- A `readOnlyHint`-less real server is a Known limit, not a blocker.
- Phase 4 splits after Task 12; old Tasks 13–18 are Phase 4b Tasks 1–6.

## Owner items

1. **Publishing the client library.** When will `io.anytype.apibridge:api-bridge-client:0.50.4` (or later) be published
   to GitHub Packages? Until then builds use the local repository from `scripts/anytype-client.sh`. The library PiDroid
   builds is `AK` commit `5cb15275b7f15442d67437b6f1740915f4255e2d` (`pr1`, committed 2026-11-23, contained in the fork's
   tag `0.50.4-garyp.3`). GitHub Packages answered 404 for it on 2026-12-08: there is no publish date yet. Please give
   one, or say the local build is the long-term route.
2. **"Add Anytype" placement.** It is an outlined button at the top of Settings → MCP servers, beside the `Add server`
   button, hidden while an Anytype server exists (Task 8). Move it if you prefer it elsewhere (for example inside the
   `Add server` sheet).
3. **A new connect waits up to 55 s for a hung older one** (Task 3 Minor 4, ruled above). Two binds are never in
   flight; the cost is a delay after a settings change while a bind hangs. Say if you prefer cancelling the older one.
4. **A stray `/nonexistent/io/anytype/...` tree** on the build machine: a Gradle build in Task 1 ran with
   `HOME=/nonexistent` and wrote its Maven local cache there. The agents' deletes were refused, so it is still there;
   you may delete `/nonexistent`. (Also `/tmp/claude-0/m2test.G0EvQJ`, a test scratch directory from Task 1.)
5. **Optional bridge changes (suggestions only; PiDroid works without them):**
   - a listener-close signal or key rotation on account stop, which closes the port-squatting residual (`DESIGN`
     Risk 1);
   - the approval's access level and space grant in `ApiEndpoint`, so PiDroid can show them;
   - ~~`readOnlyHint` on heart's read-only small-tier tools~~: already present in `0.50.4-garyp.3` (`spaces`, `find`,
     `read`, `describe`; seen in the real run), so nothing is needed;
   - object ids in `find`'s handles, so approval cards for edits can show more than a number.
6. **Other Anytype builds.** Only the fork's certificate is trusted. An official build that ships the bridge, or a dev
   build signed with another key, needs its certificate added to `ANYTYPE_TRUSTED_CERTS`.
7. **The library's own unit tests** have not run here (Maven Central 429, above). Run `scripts/anytype-client.sh
   --force` once where Maven Central is reachable; a `tests: FAILED` there is an upstream bug to report.
8. **A real-phone run.** The real-Anytype run used an x86_64 emulator. The arm64 APK the owner asked for is the device
   check of the same flow (Add Anytype, approve, a call, revoke).

## Phase wrap-up: controller ledger (copied before the workspace was deleted, 2026-12-08)

### Every ledger ruling, in order

- Ruling: adopt every proposed ruling in preflight.md. F6 note: the session proxy lists maven.pkg.github.com among injected-credential hosts and an unauthenticated probe returned "package does not exist" (not 401), so Task 1 records the cloud result once; declaring the repo stays gated per F6 — cost if wrong: cloud builds use the local repo.
- Ruling: owner asked to start Task 1 while Phase 4 wraps up (2026-12-08). Split Task 1: part A now (scripts/anytype-client.sh, the standalone library build to ~/.cache/pidroid-anytype/m2, ui/android Gradle repo wiring, dependency); part B after Task 12 commits (scripts/test.sh and emulator-selftest.sh --if-missing hooks). Waiting findings F5, F8, F9, F13, F14 re-checked before Tasks 4, 5, 9, 10 — cost if wrong: a merge fix in part B.
- Ruling: the library's own unit tests stay unrun for now (Maven Central 429 ×4 on robolectric nativeruntime) — they are upstream's tests of upstream code; PiDroid's Tasks 7/9/10 test the integration; retry `scripts/anytype-client.sh --force` at phase end — cost if wrong: an upstream bug surfaces in PiDroid's own tests instead.
- - F9: all = 48 (Phase 4 end record), ui = 37 at Phase 4 end (preflight said 38 — Ruling: Task 10 takes ui from the Phase 4 end record, 37 + this phase's journeys — cost if wrong: a wrong count in the plan text).
- Owner (2026-12-08): build an APK for the owner to test when the Anytype phase is done → phase-end deliverable (x86_64 + arm64 debug or release? Ruling: arm64-v8a release-config APK signed with the debug key, plus x86_64, sent via SendUserFile — owner tests on a phone; cost if wrong: one rebuild).
- Ruling: carry Minor 2 (attach joining an unattached connect loses retry state) into Task 4, which wires attach; carry Minor 1 (hop_failed not tied to the key/port it hit) into Task 5, which calls hop_failed with the hop's generation; accept Minor 4 (a new connect waits out a hung older one, up to 55 s) as a decision for the owner — never two binds in flight — cost if wrong: up to 55 s delay after a settings change during a hung bind. Minors 3, 5, 6 → final review.
- Ruling: round 1 fixes I1 (drop_key on leaving Ready for any non-Ready state; test reconnect_while_ready_drops_endpoint) plus M1 (serialize notice add/dismiss), M2 (send endpoint_changed unconditionally after first boot), M3 (debug_assert Arc::ptr_eq anytype/mcp) — cheap and in the same code; M4, M5 → final review — cost if wrong: a slightly larger round.
- Ruling: the remote flakes are not parked — they come from Task 4/5 code and would fail phase-end runs; after Task 5's review, the round (or a dedicated debug step by the Task 5 implementer) diagnoses them with systematic-debugging before Task 6 — cost if wrong: one extra round.
- Ruling: accept implementer Decision 5 (check_port failing code returns the new state's line, within the Copy template) — cost if wrong: a copy tweak. Round 1 fixes I1 + Minors 1 (ticket carries an install counter/key digest), 2, 3 ("Reconnecting…." punctuation), 4 (await stop), 5 (collides_with uses the reaches rule), and diagnoses the remote-parallel flakes with systematic-debugging (root cause + fix, or evidence it is a rig artifact) — all in code this task owns; Minor 6 → final review — cost if wrong: a longer round.
- Ruling: accept Decision 1 (the Cooldown text only for a fast refusal; a fast approval is success, not a cooldown) — cost if wrong: one copy condition. Accept "Add Anytype" as a top-of-list button, shown as an owner placement item. Minors 2 (stale cooldown line), 3 (empty-package guard), 5 (no retry after a failed auto-save) and the untestable 1 s boundary → final review.
- Ruling: keep UI_ONLY / PIDROID_ONLY (opt-in single-journey runs; defaults unchanged; useful for later phases) — cost if wrong: two small reverts. Minor 2 (post-rotate call asserts nothing; raw Connection refused text) → final review with the copy question.
- Ruling: one fix wave for I1 (a)–(c), I2, M1, M2, M4, M5, M6 — all small and in this phase's code; M3 (pre-existing, broad) and the reviewer's "can wait" items → Phase 4b carries recorded in RULINGS — cost if wrong: one more round in 4b.
- Ruling: park N1–N3 as Phase 4b carries (no second fix wave; all display-only) — cost if wrong: a missing cooldown hint or a less specific reason line until 4b.
- Ruling: run PIDROID_REQUIRE_AUDIT=1 scripts/test.sh once more after the APK build, because the fix wave changed test.sh (M6) after the phase-end run — cost if wrong: ~30 min.

### After the final review

- Final review (opus): with fixes — I1 raw transport text, I2 deferred table. Fix wave 97f1d7a, f522daf, 3f5ff30, 6660d23, baa169f; scoped re-review: all addressed, no new Critical/Important.
- Parked to Phase 4b: N1 cooldown line can be cleared by a late `connecting` update; N2 the removal remap can replace a more specific Copy with "Reconnecting…"; N3 two hand-formatted spots in frb_hidden modules.
- Final `PIDROID_REQUIRE_AUDIT=1 scripts/test.sh` after the fix wave: PASS (remote pass 98/1 skipped, Flutter 463, Anytype manifest checks pass).
- Owner APK: arm64 release config, debug-signed, `app.pidroid.dev`, from baa169f, SHA-256 1512b6a39dea4d2c5d76d44df0f6a450d9c466d43b25343cbf94eb213caf506f.
