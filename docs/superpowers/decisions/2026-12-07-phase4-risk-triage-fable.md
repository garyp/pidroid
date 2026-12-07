> Advice from a Fable subagent (owner direction 2026-12-07, CLAUDE.md). Advisory only: the controller rules on each item in the Phase 4 plan.

# PiDroid v2 Phase 4: risk triage (Fable's advice, 2026-12-07)

Advice only; the owner decides. Paths are relative to `/home/user/pidroid`.
`SPEC` = `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`; `PLANS` = `docs/superpowers/plans`;
`CORE` = `core/pidroid-core`; `APP` = `ui/android/app`.

**What I checked and what I did not.** I read SPEC §7.1, §7.3, §7.8, §9–§12, every rulings file's deferred / parked /
accepted sections, the 2h ledger, the manifests, `build.gradle.kts`, and the code cited below. I ran no tests and
measured nothing. Play-policy statements are from memory, not from the current policy pages: the Play review must
re-read them (CLAUDE.md "Check upstream"). Severity means realistic harm to a user or a leaked secret; likelihood
assumes a sideloaded public release to strangers, not the owner's own phone.

## 1. Ranked list

Calls: **MUST** = fix before release; **CHEAP** = fix in Phase 4 if cheap; **DEFER** = later, with when.

| # | Risk or open issue | Severity | Likelihood | Call | Reasoning |
|---|---|---|---|---|---|
| 1 | **Agent-drafted code runs in-process before the user approves anything.** A proposal runs the draft's tests in the sandbox runtime (`CORE/src/ext/proposal.rs:418`), which is a thread of the core process (`CORE/src/runtime/sandbox.rs:1-5`). SPEC L732 accepts the engine memory-safety risk only "until Phase 4". | Critical: every key and OAuth refresh token, `policy.db`, raw network | Low (needs injection plus a QuickJS-ng exploit), but no tap is required | **MUST** | This is the one path where attacker-chosen JS reaches the engine with zero consent. Move extension tests to the per-job isolated child that codemode already uses (`APP/src/main/AndroidManifest.xml:117-121`); the job has an empty host table, so it is cheap. Do this whatever is decided on the full split (§3). |
| 2 | **Release build is signed with the debug key**, id `app.pidroid.dev`, label "PiDroid dev" (`APP/build.gradle.kts:112-121`). | Critical: a debug key is not a protected key; whoever has it ships an update that reads the data dir | Certain if unchanged | **MUST** | Release key, its custody and backup, the final applicationId, and a documented update channel (Obtainium source). An id change later is a data-losing reinstall for every user. |
| 3 | **Prompt injection exfiltrates through channels that never show a card** (SPEC L737, L743). `mcp:<server>/<tool>` is allowed when the *server* says `readOnlyHint` (SPEC L360; `CORE/src/mcp/mod.rs:196-208`), the tool's arguments carry data out, and the server's `instructions` (8 KiB) enter the system prompt (`runtime-js/src/builtins/mcp-http/index.ts:37-38,121-148`). | High: conversation content, files, attachment text; not secrets | High once a user has `web_fetch` plus one MCP server or one "Always" site grant | **MUST** (narrow) | Do not try to solve injection (privacy labels stay Later). Do: (a) make suite class A (§4) pass; (b) pin read-only auto-allow to the tool list the user saw, and ask again when a tool's name, description or schema changes (rug pull; nothing binds this today, and `PLANS/2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md:61` parks a neighbouring gap); (c) decide whether a new server defaults to "Ask before every tool". |
| 4 | **ChatGPT sign-in ships upstream's client id `dynamic_agent_client`** (`CORE/src/providers/oauth.rs:13-17`; owner item 1, `PLANS/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md:114-116`). | High for the user: their OpenAI account acts under an id PiDroid was never issued; suspension or sudden breakage. Legal exposure for the owner | Medium | **MUST** (decide) | Either PiDroid qualifies and gets its own id, or release builds compile the method out. "Ship and see" puts the cost on users' accounts. This is the only owner item of 2h I rank this high. |
| 5 | **Approval-card integrity beyond forging.** No arming delay: a card that appears under the user's thumb takes the tap (`ui/lib/trusted/approval_card.dart:86-105,290-316`; "no minimum display time on Install" is an accepted residual, `PLANS/2026-12-01-pidroid-v2-phase2a-rulings.md:90`). I found no overlay protection in `APP/src/main` (grep for `filterTouchesWhenObscured`, `setHideOverlayWindows`: nothing). Card fidelity gaps are parked: huge integers shown as f64 (`…phase2e-mcp-http-rulings.md:65-66`), a local-network card shows the host, not the pinned IP (`PLANS/2026-12-02-pidroid-v2-single-path-approvals-rulings.md:36`). | High: one wrong "Always / site and subdomains" is a standing exfiltration channel | Low to medium (the agent controls when a card appears) | **MUST** test, **CHEAP** fix | The whole model rests on "the user approved what the card showed". A ~500 ms arming delay and `setHideOverlayWindows(true)` are small. Shown value must equal sent value: render the integer from its source text. |
| 6 | **The full `isolatedProcess` split of the agent runtime** (SPEC L732, L851). | Critical (same as 1) | Low after row 1: it then needs a user-approved extension, or a data-only engine bug | **MUST measure and design; build unless §3's stop conditions hit** | See §3. |
| 7 | **Spend cap default is too loose to be a spend control**: 1,000 requests and 1 GiB a day (`CORE/src/gateway.rs:36-44`; SPEC L742). The spike notes no cumulative CPU budget (`docs/superpowers/spikes/2026-11-24-spike-0.1-js-host.md:106`) and O2 dropped the rolling one (`PLANS/2026-11-26-pidroid-v2-phase1a-rulings.md:42`). | Medium to high: hundreds of dollars in a day on a large-context model; a subscription sign-in instead burns the plan's quota | Medium (loops, injection, a buggy extension) | **CHEAP** | Lower the defaults (order of 200 requests, 100 MiB) and make first-run state the number. A constant, not a design. |
| 8 | **No supply-chain or CA maintenance story.** No `cargo audit`/`cargo deny`/`npm audit` in `scripts/` (grep: none), no CI directory, CA roots compiled in and pinned (`core/Cargo.toml:15`; `CORE/src/egress/mod.rs:713`). The bundled JS (pi-ai, pi-durable, pi-mcp, A2UI) is the largest untrusted-by-design surface and changes fast. | High if a dependency is hostile (it sits inside the runtime with every grant); medium for stale roots | Low per release, rises with time | **CHEAP** | Add the audits to `scripts/test.sh` and write down who rebuilds when a CVE or root change lands. A sideloaded app has no forced update, so the release notes must say how users learn of a fix. |
| 9 | **Play policy** (SPEC L753): `USE_EXACT_ALARM` (`APP/src/main/AndroidManifest.xml:11`) is, as I recall, limited on Play to alarm and calendar apps; `specialUse` FGS needs a declaration and review (L90-93); agent-installed extensions run downloaded/generated code; generative-AI apps need in-app reporting of offensive output; Data safety form and privacy policy. minSdk 36 (`build.gradle.kts:96`). | No user harm; blocks or removes the listing | High if Play is the channel | **MUST** review, **DEFER** fixes unless Play is the release channel | The review is cheap and decides the channel. If the answer is "sideload/Obtainium for v1", write that in the spec and stop. Phase 11 makes the code-loading question much harder, so answer it now. |
| 10 | **Sign-in listener and Android IPC surface.** Fixed port 1455 (`oauth.rs:77`); exported `SignInReturnActivity` (`AndroidManifest.xml:72-85`); hyper's own 431/400 answers skip the cap (2h ledger, Task 4 minor); debug-only components must be absent from release. | Medium: denial of sign-in by a port squatter; code interception is blocked by PKCE | Low | **CHEAP** (tests only) | The design is sound (PKCE, state, caps, `NEW_TASK` fix). Put it in suite class D and add a release-manifest assertion. |
| 11 | **Install control is integrity, not security** (SPEC L739); diff cut at 3,000 lines / 256 KiB can hide code; grants are global (`…phase2a-rulings.md:90`). | Medium: a hostile extension gets persistence and hook bypass, but no more grants than the runtime | Low to medium | **CHEAP**: show "N lines not shown" as a refusal to install, not a note | Keep "accepted" for the rest; OD-14's advisory layer stays Later. Re-assess at Phase 11. |
| 12 | **Durable storage migration with no prior backup** (SPEC L725, OD-17). | Medium: loss of conversations on a bad upgrade | Low per upgrade, certain over time once there are users | **CHEAP**, else **DEFER** to the first post-release Durable bump | The pre-release "no migrations" policy ends at release. A file copy of the facade databases before opening with a newer bundle is small and removes the row. |
| 13 | **Approval fatigue** (SPEC L738); page cards preselect 1 hour (`approval_card.dart:56-62`). | Medium (leads to row 3 and 5 outcomes) | High | **DEFER** to Phase 10 (UI review), measure in Phase 4 | Count cards per journey in the emulator runs so Phase 10 has data. |
| 14 | 2h owner item: **`shortService` (~3 min) vs the 5-minute sign-in timeout**; the service stops, the listener stays (`APP/src/main/java/app/pidroid/signin/SignInService.kt:19,94-96`). | Low: a slow sign-in can fail if the process is killed | Low | **DEFER** (accept; note in Known limits) | Fails closed, user retries. |
| 15 | 2h owner item: **`FLAG_DEBUGGABLE` as the test-hooks proxy** (`APP/src/main/java/app/pidroid/HostChannel.kt:239`). | Low: it only widens which sign-in URLs Kotlin opens, in a debuggable build | Very low | **CHEAP** | Use a debug source-set constant, as the reviewer suggested; one line, and it removes a class of "is this build debug" doubt from the suite. |
| 16 | 2h owner items: **debug APK binds 1455**; **cancel during the exchange ends Done** (`…phase2h-sign-in-rulings.md:97`). | Negligible / low (the user sees "signed in" after pressing Cancel; a credential is stored they tried to stop) | Low | **DEFER** the port (dev-only); **CHEAP** the cancel | For the cancel: either delete the credential stored after a cancel, or say "Signed in" plainly. Storing a token the user cancelled is the wrong default for a credential. |
| 17 | **Power loss repeats a side effect** (SPEC L740); **residual restart windows** (`PLANS/2026-12-02-pidroid-v2-phase2c-codemode-rulings.md:56-57`). | Medium: a duplicated external write (a message sent twice) | Low | **DEFER** (accepted stands) | Revisit when a write-capable device provider ships (calendar writes, after Phase 6). |
| 18 | **A buggy extension damages data; the runtime rewrites its own state** (SPEC L733-734). | Medium, recoverable by export/restore | Low | **DEFER** (accepted stands) | The mitigation is export; check in Phase 4 only that restore after a self-corrupted Durable database works. |
| 19 | Remaining parked minors (2a–2h lists). | Low | — | **DEFER**, except the three pulled up in rows 5, 15, 16 | I read them all; none other changes what a user or attacker can do. `store-write failure after refresh loses rotated token` (2h ledger Task 7) fails closed. |

Disagreements with the current plan, stated plainly:

- SPEC L850-855 lists four Phase 4 items. Rows 2, 4, 7 and 8 are not among them and three are release blockers.
- The spec treats "the split" as one item. Row 1 is the urgent half and is not the expensive half.
- Row 3's read-only auto-allow is a default the server controls. That is weaker than every other default in SPEC
  L345-360, and I would not carry it into a release as is.

## 2. Missing from §9

1. **Zero-consent in-process execution of drafted code** (row 1). §9 L732 names the engine bug but not that the
   sandbox runtime shares the core's address space and runs before approval.
2. **Server-controlled approval bypass and tool-definition drift** (row 3): `readOnlyHint` auto-allow, no pin on a
   tool's description or schema, server `instructions` in the system prompt.
3. **Read-only does not mean no exfiltration.** Any allowed call with arguments is an outbound channel; §9 L737 only
   speaks of "granted origins". Same for `model:<provider>` (allow): a *custom* provider's base URL is an
   always-allowed origin the model can be asked to address.
4. **Approval timing and overlay attacks, and shown-versus-sent fidelity** (row 5). §10 lists "forging approvals via
   A2UI" only.
5. **Provider terms and account risk** (row 4), including the recorded Anthropic ruling (2h ledger, Task 12): a
   class of risk §9 has no row for.
6. **Release engineering:** signing key custody, applicationId, update channel, vulnerability response (rows 2, 8).
7. **Supply chain of the bundled JS and crates** (row 8). The runtime is "untrusted", but a hostile dependency there
   still holds every grant and all conversation data.
8. **Persistent injection.** Content that survives a conversation and re-enters prompts: imported skills and Pi
   packages, Home surfaces, files in `/workspace` (allow), MCP server text. User instructions are safe (the agent
   cannot write them: `runtime-js/src/builtins/user-instructions/index.ts:5-6`); the others need a row and a test.
9. **In-surface phishing.** A surface or tool view can ask the user to type a key or passphrase into agent-owned UI.
   The frame marks it as agent content, but nothing states that trusted UI is the only place PiDroid asks for secrets.
10. **Lost or shared unlocked device.** No app lock; an "Always" grant plus stored sign-ins act for whoever holds
    the phone. Probably "accepted", but it should be written.
11. **Play policy beyond FGS and alarms** (row 9): code loading, generative-AI content reporting, Data safety.
12. **Phase 11 as a known boundary change.** `docs/superpowers/decisions/v2-list.md:16` says to re-run the
    adversarial review. Add: the Phase 4 suite must be written so it can be re-run against a core whose "fixed"
    parts are no longer fixed (tests assert properties of the Rust boundary, not of the bundled JS).

## 3. The isolatedProcess split

**My answer: split in two, and do both before a public release unless the measurement says no.**

- **Part A, extension tests out of process: yes, unconditionally.** Small (empty host table, the codemode child and
  its service already exist) and it removes the only no-consent path to the engine inside the core.
- **Part B, the agent runtime in an isolated process: yes, in Phase 4, after A.** Reasons:
  1. It is what makes the spec's first sentence about the boundary true against memory corruption. Without it "the
     Rust core holds every secret" depends on a C engine parsing attacker-influenced input all day.
  2. The cost only grows. Phases 5–9 add host calls and Phase 11 moves code across the boundary; the message-only
     interface (`CORE/src/runtime/mod.rs:58-62`) is as narrow now as it will ever be.
  3. It also buys reliability: a 256 MiB heap (`runtime/mod.rs:39`) leaves the UI process, and a runtime crash no
     longer takes the UI and core down.
  4. Headroom exists: in-process overhead was about 7 ms per turn on the emulator against a 50 ms guideline (spike
     record L42, L70).
- **Cost I expect:** not the per-turn latency. The real cost is lifecycle: binding from the foreground service,
  isolated-process death counted by `restartLimit`, boot time (already 394–756 ms, 2h rulings L34-38) paid in a
  second process, streaming model chunks across a pipe, and every Android self-test that assumes one process.

**What would change my answer:**

- Toward "defer B": more than 100 ms per turn *after* batching storage calls; a visible drop in streaming
  smoothness; cold start to Home over 1 s; restart counts that fault long tasks. Also if release means "the owner
  and invited testers", not strangers.
- Toward "B is non-negotiable": any plan to ship before Part A; any released path where code runs in the agent
  runtime without a card (Phase 11's JS updates are exactly that).
- **The emulator number cannot decide alone.** x86 emulator IPC is not a Pixel's. Use it as a screen: under 50 ms,
  go; 50–150 ms, measure on the Pixel before deciding; over 150 ms, batch first, then re-measure.
- If B is deferred, record it as a release note the user can read, and keep row 1 and the suite's class E as the
  price of deferral.

## 4. The adversarial suite: order of attack classes

Existing: placeholders and hostile scripts (`CORE/tests/adversarial_secrets.rs`, 5 tests) and SQL
(`CORE/tests/adversarial_sql.rs`, 12 tests). Order for the rest, by harm times likelihood:

- **A. Injection to exfiltration, end to end.** Hostile text arrives by `web_fetch`, an MCP tool result, MCP
  `instructions`, an attachment, an imported skill. For each, try every way out: an ungranted origin, a granted
  origin's URL and body, a redirect hop, read-only MCP arguments, `device:intents.open`, `device:share`, a surface
  image beacon, a Markdown link or image (`ui/lib/safe_markdown.dart:36-37` blocks both today), a notification, a
  custom provider. Assert: nothing leaves without a card that shows the destination and the data-bearing parameter.
- **B. Approval integrity.** Forged cards in A2UI; shown-versus-granted fidelity (truncation, bidi and homoglyph
  hosts, punycode, huge integers, pinned IP); timing and overlay taps; scope widening (site and subdomains across a
  public suffix, `CORE/src/broker/site.rs:1-9`); a signal sent by the runtime itself (SPEC §7.3 step 6); replayed
  or stale approval ids; notification actions while locked.
- **C. Secrets, extended to OAuth.** Heap scan for access and refresh tokens as for API keys; tokens in logs,
  Diagnostics, audit rows, error text, exports and notifications; refresh racing a revoke; a refusal never
  triggering a refresh (2h ruling 9).
- **D. Local attackers on the device.** A hostile app against the sign-in listener (state guessing, descriptor
  exhaustion, port squatting), the exported activities, the FileProvider paths, pending intents; and a check that
  the release manifest and release core contain no debug component or test hook.
- **E. Engine and boundary robustness.** Hostile input to every host function's decoder (`CORE/src/boundary.rs`),
  capability calls with no grant from tools, hooks, background tasks and codemode (one per capability, SPEC L783);
  fuzzing the child-process protocols. After the split this is where a compromised runtime attacks from.
- **F. Egress.** SSRF forms, DNS rebinding against pins, the `localhost` exception (`CORE/src/egress/ssrf.rs:165-170`)
  aimed at 127.0.0.1:1455, the unfiltered resolver for local-network MCP servers (`ssrf.rs:126-134`).
- **G. Persistence and core-only operations.** The runtime trying to change grants, pins, skills, instructions or
  secrets; crafted restore archives (largely covered already).
- **H. Resource abuse.** Spend cap from every JS path, async runaway, storage quotas, notification flooding.

A and B first: they need no exploit, only text, and they are where a real user is most likely to be hurt.
