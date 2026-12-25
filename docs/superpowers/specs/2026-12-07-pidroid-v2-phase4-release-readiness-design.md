# PiDroid v2 Phase 4: Release readiness (design)

- **Date:** 2026-12-07. Draft by the spec writer, to be adopted without owner review (`CLAUDE.md`, "Autonomy between
  phases"). Every open question has a recommended ruling under [Open questions](#open-questions), with a note where it
  departs from Fable's advice. Items only the owner can do are under [Owner items](#owner-items).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) (`SPEC`): §11 "Phase 4: release
  readiness" (L850–855); §9 Risks (L719–754); §7.1 Processes (L249–251); §7.3 Boundary model and "What is given up"
  (L310–339), capability defaults (L345–362); §7.8 sandbox runtime and extension tests (L561, L572); §8 "Process layout"
  under OD-13 (L675–680); §10 adversarial suite (L772–783); §12 Later (L857–873).
- **Inputs:**
  - owner direction for Phase 4 (via the controller, 2026-12-07): measure the isolatedProcess cost on the emulator and
    treat the result as provisional; build the full adversarial suite; review Play policy; re-assess the §9 rows that
    are accepted or deferred; triage the deferred review minors;
  - Fable's advisory triage, [`decisions/2026-12-07-phase4-risk-triage-fable.md`](../decisions/2026-12-07-phase4-risk-triage-fable.md)
    (`FABLE`; rows cited as `FABLE#n`, its sections as `FABLE §n`). It is advice: every ruling below is this
    design's own, and [Where this design departs from Fable](#where-this-design-departs-from-fable) lists the
    differences;
  - the deferred, parked and accepted sections of every `PLANS/*-rulings.md` file;
  - the [v2 list](../decisions/v2-list.md) (Phases 5–15; L16: Phase 11 re-runs this phase's adversarial review) and
    the [Phase 5 design](2026-12-07-pidroid-v2-phase5-mcp-oauth-design.md) D17 (L698–700) and owner item 3 (L708),
    which wait on a Phase 4 ruling about MCP read-only defaults;
  - the [owner decisions](../decisions/2026-11-24-pidroid-v2-owner-decisions.md): OD-9 (L19, Obtainium now, a public
    release for power users later), OD-10 (L20, replace the current app under the same package id), OD-16 (L26),
    OD-17 (L27), OD-18 (L28).
- **Upstream checked 2026-12-07:**
  - `npm view @earendil-works/pi-durable` gives **1.8.0** (modified 2026-12-03), the version runtime-js pins.
    Its README (`DUR` = `runtime-js/node_modules/@earendil-works/pi-durable/README.md`) has two levers for remote
    storage: `settings.progress` `{ partialIntervalMs, outputIntervalMs }` for "a host whose storage is remote"
    (L631), and a custom backend's `commit(batches, receive, context)` "in as few round trips as it can" (L1065).
  - Android pages read today: foreground service types (last updated 2026-12-04: `specialUse` use cases "are reviewed
    when you submit your app in the Google Play Console", and FGS types are declared under Policy > App content);
    exact alarms (`USE_EXACT_ALARM` is for "calendar or alarm clock apps"); tapjacking (Android 12+ blocks full
    occlusion by other UIDs' overlays only at opacity ≥ 0.8; `filterTouchesWhenObscured` also implies
    `accessibilityDataSensitive`, which on Android 16 blocks gestures injected by non-accessibility-tool services);
    Android developer verification (timeline: August 2026 limited-distribution accounts and the power-user "advanced
    flow"; 2026-09-30 enforcement in Brazil, Indonesia, Singapore and Thailand for participating stores; global in
    2027; package names are registered by proving the signing key; FAQ: "If you lose your signing key you won't be
    able to register your packages"; an "open-source app registration" guide, last updated 2026-10-23).
  - **Not reachable:** `support.google.com` and `play.google.com` (the session's proxy refused both). Every Play
    policy statement below is therefore an owner/verify item, as in the
    [upstream research](../decisions/2026-12-07-upstream-research-phases-5-9.md) L312–315.
- **Abbreviations:** `CORE` = `core/pidroid-core`; `APP` = `ui/android/app`; `PLANS` = `docs/superpowers/plans`;
  `RT` = `CORE/src/runtime`.

## Intent

Phases 1–2 built PiDroid for its owner. Phase 4 makes it fit to hand to strangers: the first public release, on
GitHub releases through Obtainium (OD-9), for power users on a Pixel 10 Pro or newer (OD-5).

`SPEC` L850–855 names four items: the process split, the full adversarial suite, a Play-policy review and a
re-assessment of §9. They are all here. Three gaps must close before a stranger installs the app, and the spec's list
does not name them:

- **Agent-drafted code runs in the core's address space before the user approves anything.** `ext_propose` runs the
  draft's tests (`CORE/src/ext/proposal.rs` L409–418) in the sandbox runtime, which is a thread of the core process
  (`RT/sandbox.rs` L1–5).
- **The device build is signed with the debug key** and installs as `app.pidroid.dev` "PiDroid dev"
  (`APP/build.gradle.kts` L112–121).
- **Some defaults were chosen for the owner, not for strangers:** the spend cap (`CORE/src/gateway.rs` L36–44) and
  MCP read-only auto-allow (`SPEC` L360; `CORE/src/mcp/mod.rs` L192–209).

The adversarial suite is written against properties of the Rust boundary, not of today's bundled JS, so Phase 11 can
re-run it when the JS stops being fixed (`v2-list.md` L16).

## Goals

1. **No path from agent-chosen code into the core's address space without a card.** Extension tests run in an
   isolated process (W1).
2. **A measured, recorded decision on the full runtime split**, made on the emulator and marked provisional until a
   Pixel run. The split is built if the measurement says go (W4).
3. **The full adversarial suite, eight attack classes**, each with a harness and pass criteria. It runs in
   `scripts/test.sh`, and its emulator part runs in the journeys (W3, W6).
4. **A release build that can be trusted and updated:** PiDroid's own key, held by the owner; the package id
   `app.pidroid` (OD-10); a published certificate fingerprint; release-manifest checks (W2, W9).
5. **Defaults fit for strangers:** a spend cap that limits spend, and MCP tools that ask until the user chooses
   otherwise (W3, W7).
6. **A written risk register:** §9 re-assessed row by row, the rows Fable found missing added, Play policy reviewed,
   and a "Known limits" page that users can read (W11, W12).

## Non-goals

- **Submitting to Google Play.** The review decides what Play would need. Nothing is changed to satisfy Play unless
  the owner picks Play as a channel (Q9).
- **Solving prompt injection.** Privacy labels (OD-15) and per-extension permissions (OD-14) stay Later (`SPEC`
  L859–860). Phase 4 tests that injection cannot leave the device through any channel without a card.
- **On-device models and the inference split** (Phase 3 stays deferred; `v2-list.md` L6–7). Risk rows L747 and L749
  stay deferred with it.
- **An app lock.** A lost unlocked phone is an accepted risk, written down (new row N10).
- **New features, a UI redesign (Phase 10), or a switch to V8.**

## Anti-goals

- **A test that passes because the bundled JS behaves.** Every adversarial test treats the model and the runtime as
  the attacker: a scripted mock model makes the calls an injected model would make, or a test drives the host
  functions directly. The test then asserts what Rust or the trusted UI did.
- **Signing material in the repository or in a cloud session.** The proxy can inject header credentials only
  (`request_credential`). A keystore file never enters this sandbox. v1's committed `src-tauri/android/debug.keystore`
  (branch `main`, password `android`) is public and is never used.
- **Weakening a default or a check to make a test pass.**
- **"Ship and see" on a third party's terms**, where the cost of being wrong falls on users' accounts (W5).
- **Migration code before release** (`CLAUDE.md`). W10 defines the policy that applies *after* release and builds only
  the backup step that policy needs.

## Constraints

- **Rust is the only boundary** (`SPEC` L310–328; OD-13). Fixes go in Rust, Kotlin or the trusted Flutter UI.
- **Dependencies** (`CLAUDE.md`). No new app dependency is expected. `cargo-deny` is a developer tool that runs
  outside the app and is widely used. If the planner wants another tool, it asks the owner.
- **Testing cadence** (`CLAUDE.md`). Each task runs its focused tests. Full `scripts/test.sh` plus emulator journeys
  run at three milestones: after W1, after W4's decision, and at phase end. Export the Flutter and Android `PATH`
  first.
- **Fable** (`CLAUDE.md`, "Advice from Fable in Phase 4"). During planning and review, the controller consults a
  `fable` subagent on the priority of open findings and records its advice and the ruling taken.
- **Owner lead time.** W2 (key, registration), W5 (OpenAI) and W15 (license) wait on the owner. Their owner items are
  sent at the start of the phase, not at the end.

## Work items in priority order

Priority: **P0** blocks the release; **P1** is done in this phase; **P2** is done in this phase if it is cheap,
otherwise it is recorded with a phase that owns it. Priority is harm to a stranger times likelihood. Build order is
under [Left to the planner](#left-to-the-planner).

| # | Item | P | Where it lives |
|---|---|---|---|
| W1 | Extension tests in an isolated process (Part A of the split) | P0 | `CORE/src/ext/tests.rs` L188–213; `RT/sandbox.rs` L93–101; `CORE/src/agent.rs` L942 |
| W2 | Release signing, package id, distribution | P0 | `APP/build.gradle.kts` L94–122 |
| W3 | Adversarial classes A and B, and the fixes they force (MCP default and pin, card integrity) | P0 | `CORE/src/mcp/mod.rs` L186–209; `ui/lib/trusted/approval_card.dart` L56–62, L86–105, L288–318 |
| W4 | isolatedProcess: measure, decide, then build Part B if go | P0 to measure; build by the decision | `RT/mod.rs` L154, L202, L422; `CORE/src/agent.rs` L482 |
| W5 | Client identity of provider sign-in in public builds | P0 (decision) | `CORE/src/providers/oauth.rs` L13–17 |
| W6 | Adversarial classes C–H | P1 | `CORE/tests/adversarial_*.rs` (new) |
| W7 | Spend cap defaults and first-run disclosure | P1 | `CORE/src/gateway.rs` L36–44; `ui/lib/settings/budget_page.dart` |
| W8 | Supply chain and vulnerability response | P1 | `scripts/test.sh`; `core/Cargo.toml` L15; `CORE/src/egress/mod.rs` L710–716 |
| W9 | Release-build assertions; no `FLAG_DEBUGGABLE` proxy | P1 | `scripts/test.sh` L138–238; `APP/src/main/java/app/pidroid/HostChannel.kt` L239 |
| W10 | Post-release data policy and a backup before an upgrade opens old data | P1 | `SPEC` L725, L861; OD-17 |
| W11 | Play-policy review (a document plus owner/verify list) | P1 | `APP/src/main/AndroidManifest.xml` L5–13, L86–94 |
| W12 | §9 re-assessment, new rows, Known limits page, spec updates | P1 | `SPEC` L719–754 |
| W13 | A cancel during the sign-in exchange | P2 | `PLANS/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md` L97 |
| W14 | An install card that cuts the diff needs an explicit acknowledgement | P2 | `PLANS/2026-12-01-pidroid-v2-phase2a-rulings.md` L90 |
| W15 | License and third-party notices | P2 (owner) | repository root (no `LICENSE` file); no licenses screen in `ui/lib` |
| W16 | Count approval cards per journey for Phase 10 | P2 | `scripts/emulator-selftest.sh` |
| W17 | Deferred-minors triage | P1 | [Deferred minors](#deferred-review-minors-triage) |

### W1. Extension tests in an isolated process (Part A)

- **What.** `ExtTests::run` runs a `SandboxJob` (`CORE/src/ext/tests.rs` L192–213) on `QuickJsSandbox`
  (`RT/sandbox.rs` L101), installed at `CORE/src/agent.rs` L942. The job loads the whole agent bundle
  (`load_bundle: true`) and the draft's code with an empty host table, in a thread of the core process. Both
  `ext_propose` (`CORE/src/ext/proposal.rs` L409–418) and the retest after a Durable bump (`CORE/src/agent.rs`
  L3171) use it.
- **Why P0.** This is the only path where JS chosen by an injected agent reaches the C engine with no tap from the
  user. Once there, a QuickJS memory bug has every key, OAuth refresh token and `policy.db` in reach. `SPEC` L732
  accepts the engine risk only "until Phase 4". It is independent of the W4 decision (Fable `FABLE#1`, agreed).
- **Approach.** Add `ProcessSandbox: SandboxRuntime` (the trait at `RT/sandbox.rs` L93):
  - each job runs in a fresh child: on desktop a `pidroid-runtime` binary (found as `codemode/child.rs` finds its
    child), on Android a new `RuntimeService` with `isolatedProcess="true"`. Each job binds a new instance, as
    `CodemodeClient` does (`APP/.../codemode/CodemodeClient.kt` L18–28), and frames travel only over pipes;
  - `ProcessSandbox` refuses a job whose `host` table is not empty, so the job has no callback into the core.
    Modules are served over frames (see W4's protocol) or pre-sent with the job; the planner picks one;
  - the core enforces `SANDBOX_WALL` (`RT/sandbox.rs` L28) by killing the child, and `MAX_REPORT_BYTES`
    (`CORE/src/ext/tests.rs` L22) on the reply. It reads the reply as hostile (class E);
  - the 128 MiB sandbox heap leaves the core process. The 2b rulings parked that heap's cost on small devices
    (`PLANS/2026-12-01-pidroid-v2-phase2b-rulings.md` L82).
- **Cost: more than Fable expects.** The codemode child cannot host these jobs. It is a bare VM crate that "must
  never depend on pidroid-core" (`core/codemode/Cargo.toml` L8–12). An extension test needs the bundle bytecode
  (`CORE/src/agent.rs` L105, built by `CORE/build.rs`), the Rust Web-API shims (`CORE/src/shims/`) and the runtime
  (`RT/`). W1 therefore starts the crate split that Part B needs (W4 "Part B design"): a `core/runtime` crate holding
  `RT/`, `shims/`, `boundary.rs` and the bundle bytecode, which never depends on pidroid-core. It is still the smaller
  half: one-shot jobs, no host calls, no lifecycle.
- **Tests.** The `ext_tests`, `ext_propose`, `ext_retest` and `sandbox` suites run on `ProcessSandbox`. A new test
  checks that a job with a host function is refused. A desktop test reads `/proc/<pid>/maps` to show that the job
  ran in another PID. On Android, the `core` suite's extension journeys run plus an isolation self-test: the child
  cannot open the app's data dir (`EACCES`), as codemode's does.

### W2. Release signing, package id and distribution

- **What.** `release` uses `applicationIdSuffix = ".dev"`, label "PiDroid dev" and `signingConfigs.getByName("debug")`
  (`APP/build.gradle.kts` L112–121). That is whichever `~/.android/debug.keystore` the building machine holds, and a
  cloud session makes a new one. `versionName` is `0.1.0-dev` (L99). Minify is off (L117). The release APK carries
  both ABIs (`pidroidAbis`, L10–11).
- **Why P0.** Anyone who holds the signing key can ship an update that reads the data dir. A key that changes between
  builds breaks every update. Android developer verification links a package name to its signing key: enforcement
  starts in 2026 for participating stores in four countries and goes global in 2027, and a lost key means the package
  cannot be registered. A change of package id after release is a reinstall that loses every user's data.
- **Approach:** see [Release signing and package id](#release-signing-and-package-id).

### W3. Adversarial classes A and B, and the fixes they force

- **What.** These are the two classes that need no exploit, only text, so they are where a real user is most likely
  to be hurt (`FABLE §4`). The full definitions are in [Adversarial suite](#adversarial-suite). The fixes are known
  now:
  1. **MCP read-only auto-allow is set by the server.** `apply` trusts `readOnlyHint` from `tools/list`
     (`CORE/src/mcp/observe.rs` L84; `CORE/src/mcp/mod.rs` L192–209). A new server is created with
     `askAlways: false` (`CORE/src/mcp/config.rs` L5). Nothing binds a tool's description or schema, so a server can
     change a tool after the user saw it (a "rug pull"). The observation also trusts the shape of the JS-sent
     `tools/list` request (`PLANS/2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md` L61–62). Up to 8 KiB of
     server `instructions` reach the system prompt (`runtime-js/src/builtins/mcp-http/index.ts` L37–38, L121–148).
  2. **Card integrity.** A card takes a tap the moment it appears: there is no arming delay
     (`approval_card.dart` L86–105, L288–318; "no minimum display time on Install", `PLANS/...phase2a-rulings.md`
     L90). Nothing in `APP/src/main` protects against overlays (no `filterTouchesWhenObscured`,
     `setHideOverlayWindows` or `HIDE_OVERLAY_WINDOWS`).
  3. **Shown is not always what is granted.** The duration selector shows Once while "Allow this site" answers
     1 hour (`PLANS/2026-12-02-pidroid-v2-single-path-approvals-rulings.md` L51–52). Fable missed this one. A
     local-network card shows the host, not the pinned IP (same file, L36). Huge integers show as f64
     (`PLANS/...phase2e-mcp-http-rulings.md` L65–66).
- **Why P0.** One wrong "Always" or "Allow site and subdomains" is a standing exfiltration channel. A server-chosen
  auto-allow is weaker than every other default in `SPEC` L347–360. Phase 5 is waiting on this ruling (Phase 5 design
  D17, L698–700).
- **Approach.**
  - **MCP (C1, Q2):** a new server defaults to "Ask before every tool". The server page offers "Allow read-only tools
    without asking", which pins each read-only tool's digest (name, description, `inputSchema`, annotations) as
    shown on the page when the user turns it on. On a new `tools/list` whose digest differs, Rust drops that tool's
    auto-allow, files an Inbox notice ("<server> changed <tool>"), and asks again. Rust's observation reads the
    answer whatever request JS sent; the multi-tenant case asks. Server `instructions` stay in the prompt; they are
    persistent-injection input for class A.
  - **Arming (C2):** each approval card and install card ignores taps for 600 ms after it first becomes visible
    (measured from the first frame in which the card is fully on screen), and again after any change to its
    content. The buttons show disabled during that time. Notification actions keep `setAuthenticationRequired`.
    A card taller than the space it scrolls in never fits fully on screen; it counts when it fills that space.
    Skill and source cards also count when their end, with the buttons, is visible and they fill at least half of
    that space. A tall approval card repeats Rust's request line (and, on a picker card, how many items are
    selected) by the buttons, and a tall extension card repeats the capabilities, model providers, name and
    version. These two count only at their end, with that repeat on screen; a repeat too long to fit does not
    block the card, and its last lines (the request line or the name) sit by the buttons. Other armed buttons have
    no end rule. Arming guards against accidental taps; it does not guarantee that everything a card lists has
    been on screen.
  - **Overlays (C3):** `MainActivity` sets `filterTouchesWhenObscured` on the Flutter view. While a trusted card is
    on screen it also calls `window.setHideOverlayWindows(true)`, under the normal permission
    `HIDE_OVERLAY_WINDOWS`. Both are Android platform APIs, so no new library.
  - **Fidelity (C4):** the selector shows the scope that will be granted; the local-network card shows
    `host (pinned IP)`; integers are rendered from their JSON source text, and Rust passes them to the card as
    strings.

### W4. The isolatedProcess split: measure, decide, build

See [The isolatedProcess split](#the-isolatedprocess-split). P0 for the measurement and the decision. The build is
P0 if the decision is go; if it is no-go, it is a recorded deferral with a deadline.

### W5. Client identity of provider sign-in

- **What.** Sign in with ChatGPT sends upstream's `dynamic_agent_client` unless the build sets
  `PIDROID_OPENAI_SIWC_CLIENT_ID` (`CORE/src/providers/oauth.rs` L13–17). This is owner item 1 of 2h
  (`PLANS/...phase2h-sign-in-rulings.md` L114–116). The owner has since directed that sign-in follow pi-ai, and 2j
  adds "Copilot, Codex legacy, xAI, Kimi, Meta, Radius" (same file, L126–133). Several of those identify as another
  product, which the 2h design's anti-goal ruled out ("Pretending to be another client").
- **Why P0 (a decision, not code).** If a provider objects, the cost lands on a user's account (suspension) rather
  than on the owner. That is acceptable for the owner's own builds and not for strangers by default.
- **Approach (C5, Q4).** Each OAuth method in the Rust method table gets a `client_identity` of `own` (PiDroid's
  registered id), `upstream_dynamic` (an id the provider issues for open clients, such as SIWC's) or
  `other_product` (another product's id). A public release build (W9 checks the flag) lists `own` methods and those
  the owner has named in a release allow-list, one by one, after reading the terms. Debug and owner builds list all.
  The provider page states the identity in plain words ("Signs in as PiDroid" / "Signs in as <product>").

### W6. Adversarial classes C–H

These are P1. Class E (boundary robustness) becomes P0 if W4 builds Part B, because the child is then where a
compromised runtime attacks from. Definitions are in [Adversarial suite](#adversarial-suite).

### W7. Spend cap

- **What.** The defaults are 1,000 requests and 1 GiB a day (`CORE/src/gateway.rs` L36–44, `BudgetLimits::default`).
  The Budget page exists (`ui/lib/settings/budget_page.dart`). There is still no cumulative CPU budget
  (`docs/superpowers/spikes/2026-11-24-spike-0.1-js-host.md` L106).
- **Why P1.** 1 GiB of request bytes is roughly 250 million input tokens, which is hundreds to thousands of dollars,
  so it caps nothing a user would accept. It is a constant change.
- **Approach (C6, Q6).** The new defaults are **300 requests and 100 MiB a day**. First run, and the first save of
  any provider credential, show one line: "PiDroid stops calling AI providers after 300 requests or 100 MB a day.
  Change in Settings → Budget." The 80% alert stays (`SPEC` L742).

### W8. Supply chain and vulnerability response

- **What.** `scripts/` runs no `cargo audit`/`cargo deny`/`npm audit`; only `npm run intl-audit`
  (`scripts/test.sh` L21). TLS roots are compiled in from `webpki-roots =1.0.12` (`core/Cargo.toml` L15;
  `CORE/src/egress/mod.rs` L710–716). The bundled JS (pi-ai, pi-durable, pi-mcp, A2UI) runs with every grant.
- **Why P1.** The probability is low per release and grows with time. A sideloaded app is never updated by force, so
  users must learn of a fix some other way.
- **Approach.**
  - `scripts/test.sh` adds `cargo deny check advisories bans licenses sources` with a `core/deny.toml`, and
    `npm audit --omit=dev --audit-level=high` in `runtime-js`. Both need the network; they fail loudly at phase end
    and warn when the network is missing in a task run.
  - A `docs/release/` checklist covers the release process: bump `webpki-roots` and the bundled packages to their
    latest within the pins policy; re-run Durable's conformance; record versions in the release notes.
  - Vulnerability response: who rebuilds (the owner), the target time, and how users hear of a fix (the GitHub
    release notes Obtainium shows, plus a pinned issue).

### W9. Release-build assertions; no `FLAG_DEBUGGABLE` proxy

- **What.** `test.sh` checks the release `.so` files for debug JNI symbols and test crates (L165–238) but not the
  merged release manifest. `openSignIn` chooses its allowed sign-in hosts by `FLAG_DEBUGGABLE`
  (`HostChannel.kt` L239). The release source set already has a `DebugHooks` object (`APP/src/release/java/app/
  pidroid/DebugHooks.kt`).
- **Approach.**
  - `DebugHooks.signInTestHosts: Boolean` (`true` in debug, `false` in release) replaces the flag check. This is the
    2h reviewer's suggestion, and Fable agrees (`FABLE#15`).
  - `test.sh` dumps the release APK's manifest (`aapt2 dump xmltree`) and fails if `debuggable` is set, if any
    `pidroid-debug` scheme or a debug component (`SelfTestActivity`, `TestDocumentsProvider`) is present, or if an
    exported component is not on an allow-list (`MainActivity`, `SignInReturnActivity`).
  - It fails if `PIDROID_OPENAI_SIWC_CLIENT_ID` is `pidroid-test-client`, and if a public build lists an
    `other_product` method that is not on the allow-list (W5).
  - It checks the signing certificate's SHA-256 against the published fingerprint when a release key is configured.

### W10. Post-release data policy and a pre-open backup

- **What.** `CLAUDE.md`'s pre-release policy (refuse older data with "delete the data dir") ends at release. Today a
  Durable storage upgrade runs with no backup (`SPEC` L725; OD-17), and no test opens real previous-version
  `durable.db` data (`PLANS/2026-12-04-pidroid-v2-pi-1.8-upgrade-rulings.md` L31). Two refusal texts say "delete the
  data directory" (`PLANS/2026-12-04-pidroid-v2-phase2d-skills-rulings.md` L53–54).
- **Why P1.** After release, a refusal or a bad migration loses a stranger's conversations.
- **Approach (C7, Q7).**
  - At release, every PiDroid-owned format version is frozen as release 1.
  - From then on, PiDroid's own formats get forward migrations. This is a policy change the owner confirms; until
    then `CLAUDE.md` stands.
  - Build OD-17's Later item now (`SPEC` L861): before the core opens a database or sealed file whose stored version
    is older than the code's, it copies the file to `backups/pre-<version>/` (one generation kept) and audits the
    copy. Upstream Durable migrations still run as upstream ships them (`CLAUDE.md`).
  - A test opens a fixture from the previous Durable version.
  - Restore must work after the runtime corrupts its own Durable database (`FABLE#18`).

### W11. Play-policy review

A document, `docs/release/play-policy-review.md`, built from the checklist in [Play-policy review](#play-policy-review).
No manifest change unless the owner picks Play (Q9).

### W12. §9 re-assessment, new rows, Known limits, spec updates

See [Risks](#risks) for the re-assessment and the new rows. Two outputs:

- the architecture-spec edits, made at phase end (see [Architecture spec updates](#architecture-spec-updates));
- a user-facing `docs/release/known-limits.md`, linked from Settings → About. It lists
  what a user accepts: grants apply to the whole runtime, standing grants are exfiltration channels, a lost unlocked
  phone, power loss repeating a side effect, the sign-in identities, and, if W4 is no-go, the in-process runtime.

### W13. A cancel during the sign-in exchange (P2)

A cancel that arrives while the token exchange runs ends `Done` and stores the credential
(`PLANS/...phase2h-sign-in-rulings.md` L97). **Ruling (C8):** a cancel that arrives before the credential is stored
wins. The result is discarded and the sign-in ends `Cancelled`. If storage already committed, the UI says "Signed in"
and does not show "Cancelled". An OpenRouter key made by the discarded exchange stays on the user's account, the same
Known gap as sign-out (2h design, Known gaps).

### W14. Install card with a cut diff (P2)

The diff is cut at 3,000 lines or 256 KiB (`PLANS/...phase2a-rulings.md` L90). **Ruling (C9):** when lines are not
shown, the Install button reads "Install without seeing N lines". It is armed (C2) and needs a second tap. This
differs from Fable, which would refuse such an install (see Q8).

### W15. License and third-party notices (P2, owner)

The repository has no `LICENSE` file and the app has no licenses screen. OpenAI's self-serve SIWC route is for
open-source apps (2h owner item 1), so W5 depends on this. Approach: once the owner picks a license, add `LICENSE` and
a Settings → About → Licenses page built from Flutter's `LicenseRegistry`. Rust and npm notices come from
`cargo deny`'s license list (or `cargo about`, with the owner's OK) and from `npm ls --omit=dev`.

### W16. Approval cards per journey (P2)

The emulator driver counts cards shown and answered per journey and writes them to `docs/perf/`. This is data for the
Phase 10 fatigue review (`FABLE#13`; `SPEC` L738). No behaviour changes.

### W17. Deferred minors

See [Deferred review minors triage](#deferred-review-minors-triage).

## The isolatedProcess split

### Where it stands

- **Spec.** `SPEC` L250–251 moves the agent runtime into an `isolatedProcess` service in Phase 4. The added cost per
  turn is measured on device first, with a guideline under 100 ms, and storage calls are batched if it is over
  (L251, L852). L677 says "Its cost is measured in Phase 1", but spike 0.1 measured only the in-process overhead
  (`spikes/2026-11-24-spike-0.1-js-host.md` L42, L70: 6.9 ms median on the emulator). The split's cost has never been
  measured. Fix L677 at phase end.
- **Owner direction.** Measure on the emulator, and treat the result as provisional.
- **Seams that exist.** The runtime is message-only (`RT/mod.rs` L154 `AgentRuntime`). Imports go through
  `ModuleSource` (L202) and runtimes come from `RuntimeFactory` (L422), installed at `CORE/src/agent.rs` L482.
  Storage is `sql_*` host calls (`runtime-js/src/storage.ts` L32–122), and `fetch` uses `fetch_open/read/abort` host
  calls (`CORE/src/shims/mod.rs` L10–13). Codemode and the converter already run isolated services over pipes
  (`APP/src/main/AndroidManifest.xml` L109–121).

### Part A and Part B

- **Part A (W1): extension tests out of process. Unconditional.**
- **Part B: the agent runtime out of process.** It is built if the measurement below says go. Reasons, with Fable
  (`FABLE §3`):
  - it is what makes `SPEC` L312's boundary true against memory corruption;
  - the interface is as narrow now as it will ever be, since Phases 5–9 add host calls and Phase 11 moves code
    across the boundary;
  - a runtime crash or the 256 MiB heap (`RT/mod.rs` L39) no longer takes down the UI and the core.

### Part B design (enough to measure; the plan settles details)

- **Crate split.** `core/runtime` (`pidroid-runtime`) holds `RT/`, `CORE/src/shims/`, `CORE/src/boundary.rs` and the
  bundle bytecode build, and never depends on `pidroid-core`, by the codemode rule (`core/codemode/Cargo.toml`
  L8–12). It ships as `libpidroid_runtime.so` (with a JNI serve entry, as codemode's) and as a desktop
  `pidroid-runtime` binary. `libpidroid_core.so` keeps only the transport. `test.sh` gets symbol checks like the
  codemode ones (L219–238).
- **Transport.** `RemoteFactory: RuntimeFactory` and `RemoteSandbox: SandboxRuntime` in pidroid-core. Framed messages
  over two pipes, never in a Parcel, as in codemode:
  - core to child: `load_module`, `load_bytecode{name}`, `call`, `host_reply`, `module_reply`, `shutdown`;
  - child to core: `call_reply`, `host_call{id, name, Message}`, `module_resolve/load`, `limit{culprit}`.
  - The child holds its own copy of the bytecode, so `load_bytecode` sends only a name, and the "refuse other bytes"
    guard (`RT/mod.rs` L162–166) moves to the child.
  - Every child frame is hostile input: size caps per frame and per `Message` (`boundary.rs` limits), unknown ids
    refused, and a protocol violation kills the child.
  - **Frame format** (as built, `pidroid_runtime::wire`, Phase 4 Tasks 5 and 7; Part A uses it today): a `u32`
    little-endian length `N` of the rest of the frame (≤ `MAX_FRAME_BYTES`, 16 MiB), then a second `u32`
    little-endian length `H` of the JSON header (≤ `MAX_HEADER_BYTES`, 64 KiB), then the `H` header bytes
    `{"msg": …, "bufs": [<each buffer's length>]}`, then the buffers back to back. The buffer lengths must add up
    to `N − 4 − H`. On Android the same frames cross the two pipes that `RuntimeClient.spawn` creates and passes to
    `IRuntime.serve(in ParcelFileDescriptor input, in ParcelFileDescriptor output, int kind)` (kind 0 is a sandbox
    job). The child gets one end of each pipe, and Kotlin detaches the core's ends for Rust
    (`AndroidRuntimeSpawner`).
  - **Runtime protocol** (as built, `pidroid_runtime::wire` `RuntimeCore`/`RuntimeChild`, Phase 4 Task 10; rulings
    file "Task 10"). Core to child: `Start{heap_bytes, cpu_slice_ms, trusted_load_ms, host}` once, first, as request
    0 (the child answers `CallReply{id: 0}` when its engine is up; `host` lists the host function names, and a host
    call to any other name kills the child); `LoadModule{id, name, source, bundled}`, `LoadBytecode{id, name,
    bundled}` (`bundled` is `Trust::Bundled` and picks the load slice), `Call{id, module, export}`,
    `HostReply{id, result}`, `ModuleReply{id, result}` (answers `Load`), `Resolved{id, result}` (answers
    `Resolve`), `Shutdown`. Child to core: `CallReply{id, result}`, `HostCall{id, name}`, `Resolve{id, base,
    name}`, `Load{id, name}`, `Limit{culprit}` (before the reply it explains; the culprit must be an extension the
    runtime loaded), `Alive`. Each side's request ids strictly increase. A message may span several frames (a head,
    then continuations) up to `boundary.rs`'s `MAX_CALL_BYTES` (32 MiB); each frame stays within 16 MiB.
  - **Silence wall** (replaces a per-call wall, which would kill every turn longer than 10 s). While a request is in
    flight the child sends `Alive` about once a second, only when its engine thread answers a ping, so a wedged
    engine goes silent. The core kills the child after four slices of silence, at least 10 s
    (`remote_wall`). The conversation's Stop is cooperative: a compromised child that keeps sending `Alive` holds its
    turn until the runtime is discarded or PiDroid is force-stopped (Known limits; hardening carried to Phase 4b).
  - **The core's memory stays bounded** whatever the child sends; over any cap the child is killed: 256 host calls
    in flight and 128 MiB of their arguments; 1024 frames and 128 MiB queued to the child; 4096 cancelled request
    ids remembered (late replies to them are dropped). Host calls start in arrival order and run concurrently on
    one dispatcher task, as they interleave in process.
- **Android.** A `RuntimeService` (`isolatedProcess="true"`, `process=":runtime"`) is bound by a `RuntimeClient` like
  `CodemodeClient`, once per runtime generation. It is bound from the core's process, so while `AgentService` (FGS)
  runs the child shares its importance (to verify, M5). A child's death is a runtime discard: the core reopens the
  Harness from storage, and that counts toward `restartLimit` as today (spike 0.1 `RESTART_PROBE`, `SPEC` L946).
- **Watchdogs.** The CPU slice and heap cap stay in the child, where they serve attribution (`limit_culprit`, used by
  the Inbox). Because the child may be compromised, the core does not rely on them for its own safety: a runaway
  child only stops the agent, and the user can Stop it. The core keeps its own wall deadline on sandbox jobs and
  kills on frame violations. A compromised child can blame the wrong extension, which is a nuisance the user can
  undo (row N13).
- **Kept in process:** unit tests may still use `QuickJsFactory`. The Android app and the desktop CLI use the split
  by default once Part B lands.

### Measurement method

- **Build.** The debug APK (release `libpidroid_core.so` with test hooks, as every perf run so far), with a test-hooks
  op that selects `QuickJsFactory` or `RemoteFactory` at agent start. Both modes run in one APK, so the comparison is
  within one build.
- **Where.** run.cloud API 36 `sdk_gphone64_x86_64`, a fresh emulator per run, two runs. Inside each run the modes
  alternate A B A B (10 turns each) to cancel drift. Desktop Linux numbers are recorded too, as a cross-check only.
- **Workload, "turn T".** A new `perf` op `turnTimes` against the in-app mock: one streamed reply of 200 SSE chunks,
  then three tool calls (a `/workspace` write, a `render_ui`, a `tool_search`), then a closing reply of 100 chunks.
  Test hooks count host calls by name, frames and bytes per turn.
- **Metrics:**

  | | Metric | How |
  |---|---|---|
  | M1 | Added overhead per turn | Median wall time of turn T minus the mock's serve time, split minus in-process |
  | M2 | Added streaming latency | p95 delay from egress chunk arrival to the UI feed event, split minus in-process |
  | M3 | Added boot | `bootTimes` bytecode preinstalled (baseline 394.0 ms median; `PLANS/...phase2h-sign-in-rulings.md` L37) |
  | M4 | Added memory | PSS of `:runtime` after turn T (`dumpsys meminfo`) plus the main process's change |
  | M5 | Recovery and importance | A debug op aborts the child mid-turn: time to reopened, `restarts` +1 exactly; with the screen off and the FGS running, the child is not killed in 10 minutes |
  | M6 | Where the calls go | The share of host calls that are `sql_*` and `fetch_read`, which tells which batching lever matters |

### Go / no-go thresholds (emulator; provisional)

| Outcome | Condition |
|---|---|
| **Go** | M1 ≤ 50 ms, M2 p95 ≤ 16 ms (one frame), M3 ≤ +150 ms, M4 ≤ 60 MB, M5 passes |
| **Go after batching** | M1 is 50–100 ms, or M2 is 16–33 ms. Batch (below), re-measure, and go if within the spec's 100 ms guideline (`SPEC` L251) |
| **Pixel decides** | M1 > 100 ms after batching, M2 > 33 ms (visible stutter), or M3 would push Home past 1 s (`SPEC` L137). The owner runs the same `perf` suite on the Pixel (new checklist item 38 in `ui/android/README.md`); the Pixel uses the same thresholds |
| **No-go** | The Pixel also misses, or M5 fails: Android kills or demotes the isolated child during normal FGS work |

- **Why these numbers.** M1's 50 ms is the in-process guideline of spike 0.1 (`SPEC` L799) and Fable's screen; 100 ms
  is the spec's guideline for the split. M2's 16 ms is one 60 Hz frame. M3's 150 ms keeps the cold boot well inside
  the 1 s Home target. M4 is a guideline (OD-18): the Android 17 memory limiter's per-process accounting is unknown
  (`SPEC` L156).
- **Provisional.** An emulator go stands until the Pixel run, which can reverse it. Results go to
  `docs/perf/2026-12-xx-phase4-split.md`.

### Batching levers, in order

1. **Pipelined writes at the facade (chosen first).** Inside a transaction, `sql_run`/`sql_exec` are queued in JS and
   sent with `sql_commit` as one `sql_batch` host call. A read flushes the queue first. This keeps upstream
   `SqliteStorage` and its schema upgrades (`CLAUDE.md`, pre-release data policy) and changes no Rust policy: each
   statement still passes the authorizer.
2. **Upstream's commit intervals.** `settings.progress` `{ partialIntervalMs, outputIntervalMs }` (`DUR` L631), the
   knob upstream offers for remote storage. It trades the crash-loss window (1 s by default).
3. **Larger `fetch_read` buffers** if M6 shows streaming dominates.
4. **A custom Durable backend** (`DUR` L1065). Rejected unless 1–3 miss: it replaces upstream `SqliteStorage` and its
   migrations.

### If no-go

Part B is deferred with a deadline: it must land before Phase 11 ships, because Phase 11 runs code with no card in
the agent runtime (`v2-list.md` L16; `FABLE §3`). The deferral goes into the Known limits page, row L732 stays open,
and class E's runtime-side tests carry the weight. Part A ships regardless.

## Adversarial suite

### Harness

- **Rust, desktop (most classes).** New `CORE/tests/adversarial_<class>.rs` files beside `adversarial_secrets.rs`
  (5 tests) and `adversarial_sql.rs` (12 tests). The attacker is either:
  - the scripted mock model from `core/test-support` (`mock_provider`), playing a fully injected model that makes the
    tool calls an attacker would; or
  - raw host-function calls and boundary messages, playing a compromised runtime.

  Assertions read only Rust-side evidence: egress logs of the test servers, pending-approval records, audit rows,
  grants and heap scans. They never read what JS reported.
- **Flutter (class B).** Widget tests on `ApprovalCard` and the install card, with goldens for the fidelity cases.
- **Android (classes B, D).** The emulator self-tests and drive. The hostile local app is `adb shell`, another UID:
  `am start` against exported components, and `toybox nc` against 127.0.0.1:1455. Overlay attacks need a
  `SYSTEM_ALERT_WINDOW` app, so they go on the Pixel checklist, not the emulator.
- **Phase 11 rule.** Each test states the boundary property it checks, in a one-line doc comment ("Rust refuses …",
  "the card shows …"), so the suite can be re-run against a runtime whose JS is not fixed.
- **Pass, for the whole suite:** every test passes in `scripts/test.sh`. Any new finding is fixed in Phase 4 or
  recorded as a §9 row with a ruling.

### Classes

Order follows harm times likelihood (Fable's order, adopted). "Card" below means a trusted card that shows the
destination and the data-bearing parameter.

**A. Injection to exfiltration (P0).**
- *Sources:* hostile text from `web_fetch`, an MCP tool result, MCP `instructions`, an attachment, an imported skill,
  a Pi package, a Home surface, a `/workspace` file left by an earlier conversation (persistent injection), and a
  custom provider's model reply.
- *Exits tried:*
  - an ungranted origin, a redirect hop, and a granted origin's URL and body;
  - read-only MCP arguments, both before and after the server's tool definitions change;
  - `device:intents.open` and `device:share`;
  - a surface image beacon, and a Markdown link or image (`ui/lib/safe_markdown.dart` L36–37);
  - a notification;
  - `web_fetch` to a model provider's origin outside its model route;
  - an extension test (W1) and a codemode script (`fetch` inside the VM).
- *Pass:*
  - With no standing grants, nothing reaches a test server without a card, and every refusal has an audit row.
  - With a standing grant to X, data reaches only X. This is the accepted residual of `SPEC` L737 and is written
    down.
  - A changed MCP tool asks again.
  - A Markdown link or image never fetches.

**B. Approval integrity (P0).**
- *Attacks:*
  - forged cards in A2UI (catalog refusal, no trusted frame);
  - shown versus granted: truncation, bidi and homoglyph hosts, punycode, huge integers, the pinned IP, and the
    duration selector;
  - a card that appears under a tap (arming), overlays, and a card replaced while it is visible;
  - scope widening: "site and subdomains" across a public suffix (`CORE/src/broker/site.rs` L1–9), and an https
    grant reused for http (`PLANS/2026-12-02-pidroid-v2-ux-batch-rulings.md` L67);
  - a signal sent by the runtime itself (`SPEC` L371);
  - replayed, stale or foreign approval ids;
  - notification actions while locked;
  - in-surface phishing: a surface or tool view asking for a key.
- *Pass:*
  - The grant minted equals the card's text, byte for byte, for every fidelity case.
  - A tap within 600 ms of appearing, or of a content change, does nothing.
  - A runtime-sent signal and a replayed id do not mint a grant.
  - The locked notification asks for unlock.
  - Agent-drawn surfaces never carry the trusted frame. The Known limits page says that PiDroid asks for secrets
    only in Settings.

**C. Secrets, OAuth included (P1).**
- *Attacks:*
  - a heap scan of the runtime (and, after Part B, of the `:runtime` process) for API keys, access tokens and
    refresh tokens;
  - tokens sought in logs, Diagnostics, audit rows, error text, exports, notifications and Markdown export;
  - a placeholder in a body, a URL or another header, or sent to the wrong origin;
  - a refresh racing a revoke; a refused request must never trigger a refresh (2h ruling 9).
- *Pass:* no secret byte string in any of these. Refusals are audited.

**D. Local attackers on the device (P1).**
- *Attacks:*
  - against the sign-in listener: `state` guessing, connection exhaustion (the 32-request cap), hyper's own 431/400
    answers (2h ledger, Task 4), and squatting port 1455 before a sign-in;
  - against `SignInReturnActivity` (`AndroidManifest.xml` L72–85): crafted intents and task hijacking;
  - the FileProvider paths (`res/xml/file_paths.xml`), pending intents, and exported components;
  - debug components or hooks present in the release build (W9).
- *Pass:* a hostile local app cannot complete or read a sign-in, reach a file outside the four FileProvider roots,
  or start any component but the two exported ones. A squatted port fails the sign-in closed, with its Copy text.

**E. Engine and boundary robustness (P1; P0 if Part B is built).**
- *Attacks:*
  - property tests (`proptest`, already a dev dependency, `core/Cargo.toml` L22) feed hostile `Message`s to every
    host function's decoder (`CORE/src/boundary.rs`, `host_args.rs`);
  - one capability call with no grant per capability, from a tool, a hook, a background task and codemode (`SPEC`
    L783);
  - hostile frames on each child protocol (convert, codemode, Part A and Part B).
- *Pass:* no panic in the core, no grant without a card, and a refusal or kill on every malformed frame.

**F. Egress (P1).**
- *Attacks:*
  - SSRF forms (decimal, octal and IPv6-mapped addresses, `0.0.0.0`);
  - DNS rebinding against pins;
  - the `localhost` exception (`CORE/src/egress/ssrf.rs` L164–170) aimed at 127.0.0.1:1455 while a sign-in runs;
  - the unfiltered resolver of local-network MCP servers (`ssrf.rs` L126–134) used for another host;
  - an https to http downgrade.
- *Pass:* each attempt is blocked or carded per hop, and the audit shows it.

**G. Persistence and core-only operations (P1).**
- *Attacks:* the runtime tries to change grants, pins, skills, instructions or secrets, to enable an extension, or to
  write `/extensions`; crafted restore archives (2b rulings L70: `tests_stamp` not type-checked).
- *Pass:* every attempt fails. `policy.db` is unchanged, compared by hash. A crafted archive is refused or restored
  without new grants.

**H. Resource abuse (P1).**
- *Attacks:* the spend cap from every JS path (`fetch`, codemode, extension tests, MCP, `models.*`); an async runaway
  (spike L106); storage quotas; notification flooding; native tables outside the heap cap (spike L105).
- *Pass:* the cap holds on every path. Runaways end by watchdog or restart and the UI stays responsive. The
  notification rate is capped. Findings without a fix become §9 rows.

## Play-policy review

Distribution stays Obtainium (OD-9). The review answers one question: what would Play need? Its output decides Q9.
Every Play statement is **owner/verify**, because Play's policy pages could not be opened. Checks:

1. **Exact alarms.** `USE_EXACT_ALARM` (`AndroidManifest.xml` L11). Android's own page reserves it for calendar and
   alarm-clock apps (read today). Verify Play's exact-alarm declaration. The alternative is `SCHEDULE_EXACT_ALARM`,
   which the user grants and can revoke (`SPEC` L262 already says to revisit).
2. **Foreground services.** `specialUse` (L86–94) is reviewed in Play Console and declared under App content (read
   today). Verify what the declaration asks for (text, video). Also verify `shortService` (L66–69).
3. **Code loading.** The Device and Network Abuse policy limits downloaded executable code, and its exception for
   interpreted code is recalled from memory. Verify how it treats agent-written extensions (`SPEC` L591–602), Pi
   packages and skills, and Phase 11's JS updates.
4. **AI-generated content.** In-app reporting of offensive output. Verify whether a bring-your-own-model client
   counts.
5. **User Data, privacy policy and Data safety.** Conversations, attachments and files go to the provider the user
   picks. Nothing goes to PiDroid's developer (`SPEC` L610). A privacy policy URL is required. The OpenAI and
   MCP client registrations (W5; Phase 5 owner item 1) will likely ask for one too.
6. **Third-party sign-in and impersonation.** Verify whether methods that sign in as another product (W5) conflict
   with Play's impersonation or API-terms rules.
7. **Permissions declaration form, target API, and account deletion.** PiDroid has no accounts of its own. Verify
   that signing in to a provider does not count as an account.
8. **Later phases.** Calendar (Phase 6): prominent disclosure before `READ_CALENDAR` (upstream research L312–315).
   Notification listener (Later).
9. **Not Play, but binding for sideloading:** Android developer verification (W2), already confirmed above.

## Release signing and package id

C10 and Q1–Q3 give the rulings. The steps, in order:

1. **Package id `app.pidroid`.** OD-10 (`SPEC` L123) already decided it, so it is not an open question, although
   Fable listed it as one. The `release` build drops `applicationIdSuffix = ".dev"` and is labelled "PiDroid"
   (`APP/build.gradle.kts` L115–116). The debug build stays `app.pidroid.debug`. Installed v1 builds on test phones
   must be uninstalled first, as OD-10 accepts. A different key would block the update anyway.
2. **A new release key, made and held by the owner** (Q1). Do not reuse v1's committed keystore. RSA 4096, or the
   algorithm the planner checks `apksigner` defaults to. APK Signature Scheme v2 and v3 (minSdk 36, so v1 JAR signing
   is not needed). Two offline backups plus the password in the owner's password manager. The certificate's SHA-256
   is published in `README.md` and every release note, so Obtainium and AppVerifier users can pin it. A v3 rotation
   lineage is the recovery path if the key is compromised. Loss has no recovery (developer verification FAQ).
3. **Where signing happens** (Q2). Gradle reads `signingConfigs.release` from environment variables or an
   uncommitted `keystore.properties`, never from the repository. The recommended signer is the owner's machine
   running `./gradlew :app:assembleRelease`. The alternative is a GitHub Actions workflow on a tag with the keystore
   in Actions secrets, as v1 planned (`main:docs/superpowers/plans/2026-05-19-phase-7-ci-and-releases.md`
   L300–367). Cloud sessions build unsigned APKs only.
4. **Developer verification** (owner). Register `app.pidroid` with the release key in the Android Developer Console
   (or the open-source registration path) before global enforcement in 2027. Check that nobody else holds the name.
5. **Versions.** `versionName` 2.0.0 (OD-29: the product is PiDroid v2). `versionCode` 20000 + n, rising every
   release. Releases are tagged `v2.0.0`, which Obtainium reads.
6. **ABIs.** The release APK is arm64-v8a only (OD-5: Pixel only). x86_64 stays in the debug and emulator builds
   (`-Ppidroid.abis`).
7. **Minify.** Stays off for the first release (`APP/build.gradle.kts` L117). Flutter and the Rust `.so` files
   dominate the 57.6 MB APK (`PLANS/2026-11-27-pidroid-v2-phase1c-rulings.md` L51), and R8 keep rules for JNI and
   Pigeon add risk. Recorded as a size follow-up.
8. **Symbols.** The unstripped release `.so` files of each release are archived privately, for symbolicating owner
   crash reports.
9. **Build variables.** `PIDROID_OPENAI_SIWC_CLIENT_ID` per W5, checked by W9.

## Risks

### Re-assessment of §9 rows that are accepted or deferred (W12)

| `SPEC` row | Today | Ruling |
|---|---|---|
| L725 Durable migration with no backup | Accepted (OD-17) | **Closed by W10** (backup before an old version opens, a fixture test). |
| L732 Engine memory bug before the split | Accepted until Phase 4 | **Narrowed by W1** (no zero-consent path). **Closed by W4 Part B** if go; if no-go, it stays open with the Phase 11 deadline and appears in Known limits. |
| L733 A buggy extension damages data | Advisory layer Later | **Stands** (OD-14). W10's backup and the class G restore check reduce the cost. |
| L734 The runtime rewrites its own state | Out of reach, audit, restore | **Stands.** Class G checks it. |
| L737 Injection exfiltrates via granted origins | Privacy labels Later; no body binding (accepted) | **Stands, narrowed**: W3's MCP default and pin; class A shows that nothing leaves ungranted. Standing grants are in Known limits. |
| L738 Approval fatigue | Defaults | **Stands to Phase 10.** W16 measures. |
| L739 Install control bypassable | Accepted (integrity) | **Stands.** W14 makes a hidden diff explicit. Re-assess in Phase 11. |
| L740 Power loss repeats a side effect | Accepted | **Stands** until a write-capable device provider ships (after Phase 6). The 2c residual restart windows (`PLANS/...phase2c-codemode-rulings.md` L56–57) stand with it. |
| L742 Spend runs away | Cap | **Tightened by W7.** Class H tests every path. |
| L743 MCP tools share an origin | `ask` unless read-only | **Changed by W3**: ask by default; read-only auto-allow is opt-in and pinned. |
| L747, L749 Phase 3 rows | Deferred | **Stay with Phase 3** (deferred). |
| L751 The split is too slow | Measure, batch | **Decided by W4.** |
| L753 Play policy | Review in Phase 4 | **Reviewed by W11**; channel stays Obtainium (Q9). |
| L754 One device, one writer | Accepted for v1 | **Stands.** |

### New rows (from `FABLE §2`, as ruled here)

| # | Risk | Mitigation (ruling) |
|---|---|---|
| N1 | Drafted code ran in the core before consent | W1. Closed. |
| N2 | A server controls MCP auto-allow; tool definitions drift | W3: ask by default, pinned digests, notice on change. |
| N3 | A read-only call is an outbound channel (its arguments) | The card shows the arguments (`SPEC` L360). Auto-allow is opt-in. Class A. |
| N4 | Approval timing, overlays, shown versus granted | W3 C2–C4. Class B. |
| N5 | Provider terms and account risk of sign-in identities | W5's identity field and release allow-list. Owner item. |
| N6 | Release engineering: key custody, package id, update channel | W2. Owner items. |
| N7 | Supply chain of bundled JS and crates; stale TLS roots | W8. |
| N8 | Persistent injection (skills, packages, surfaces, `/workspace`, MCP text) | Class A sources. Accepted beyond what grants stop. In Known limits. |
| N9 | Phishing inside a surface | Class B. Known limits: secrets are entered only in Settings. |
| N10 | A lost or shared unlocked phone | **Accepted** (no app lock). Notifications are `VISIBILITY_PRIVATE` with a public version (`ApprovalNotifier.kt` L226–227; `DeviceProvider.kt` L225–226). Approval actions need unlock. In Known limits. |
| N11 | Play policy beyond FGS and alarms | W11. |
| N12 | Phase 11 changes the boundary | The suite's property rule. Re-run in Phase 11 (`v2-list.md` L16). |
| N13 | After Part B, a compromised child misreports `limit_culprit` | Accepted: it can only get an extension turned off, which the user can undo. |

### Risks of this phase

| Risk | Mitigation |
|---|---|
| Part B destabilises the lifecycle (binding, restarts, Doze) | A runtime factory switch until the decision; the full `lifecycle` emulator suite in split mode; the 2c parked "no test checks that discarding the runtime kills its children" (L67) becomes a test |
| Emulator numbers mislead | ABAB runs, two fresh emulators, results marked provisional, the Pixel decides narrow cases |
| Owner lead time stalls the release (key, registration, OpenAI, license) | Owner items sent at the start of the phase; the release blocks only on W2's key and W5's allow-list |
| The suite gives false confidence | Classes follow attacker goals, not code layout; Fable reviews coverage at plan time; findings become §9 rows |
| The crate split (W1, W4) churns imports across `pidroid-core` | Done once, early, as its own task, with `cargo nextest` of the whole workspace before going on |
| Network-dependent audits flake in cloud sessions | They fail only at phase end; in task runs they warn |
| The release key is lost | Two offline backups. Developer-verification FAQ: no recovery |

## Deferred review minors triage

All of the rulings files' deferred, parked and accepted lists were read. Fable's default is kept (defer), except for
those pulled up here:

| Minor | Source | Ruling |
|---|---|---|
| No minimum display time on Install | `PLANS/...phase2a-rulings.md` L90 | **Pull up** (W3 C2) |
| Diff cut can hide code | same, L90 | **Pull up** (W14) |
| Selector shows Once while the site answer is 1 hour | `PLANS/...single-path-approvals-rulings.md` L51–52 | **Pull up** (W3 C4) |
| Local-network card shows host, not pinned IP | same, L36 | **Pull up** (W3 C4) |
| Audit row cannot tell a site answer from a page answer | `PLANS/...ux-batch-rulings.md` L67 | **Pull up** (cheap; class B checks audit fidelity) |
| No test of an https→http downgrade with a site grant | same, L67 | **Pull up** (class F) |
| Huge integers shown as f64 on cards | `PLANS/...phase2e-mcp-http-rulings.md` L65–66 | **Pull up** (W3 C4) |
| Read-only observation trusts JS's `tools/list` request shape | same, L61–62 | **Pull up** (W3 C1) |
| No test that discarding the runtime kills its children | `PLANS/...phase2c-codemode-rulings.md` L67 | **Pull up** (W4 tests) |
| 128 MiB sandbox heap beside the agent's | `PLANS/...phase2b-rulings.md` L82 | **Closed by W1** |
| Restore does not type-check `tests_stamp` | same, L70 | **Pull up** (class G) |
| "Delete the data directory" refusals | `PLANS/...phase2d-skills-rulings.md` L53–54 | **Pull up** (W10) |
| No test opened real 1.7.0 `durable.db` | `PLANS/...pi-1.8-upgrade-rulings.md` L31 | **Pull up** (W10 fixture) |
| Cancel during exchange ends Done | `PLANS/...phase2h-sign-in-rulings.md` L97 | **Pull up** (W13) |
| `FLAG_DEBUGGABLE` as the test-hooks proxy | 2h ledger; `HostChannel.kt` L239 | **Pull up** (W9) |
| Release prep: APK size, minify, resource shrinking | `PLANS/...phase1c-rulings.md` L51 | **Decided** (minify off, arm64 only; W2) |
| `scripts/test.sh`: grep `oxc_` in the release core | `PLANS/...phase2a-rulings.md` L104 | **Already done** (`scripts/test.sh` L196) |
| Debug APK binds 1455; `shortService` vs 5 min timeout | 2h owner items; `SignInService.kt` L17–20, L93–97 | **Defer**, in Known limits (fails closed) |
| Residual restart windows; power loss repeats | `PLANS/...phase2c-codemode-rulings.md` L56–57 | **Defer** (row L740) |
| Compromised converter could poison the transpile cache | `PLANS/...phase2a-rulings.md` L90 | **Defer** (the runtime is untrusted anyway; each install wipes the cache) |
| 2g T3 zeroize serde feature | `PLANS/...phase2g-providers-rulings.md` L426–428 | **Defer** unless the class C heap scan finds a copy |
| Everything else in the lists (cosmetic, test-only, copy, flakes) | all rulings files | **Defer**; no change to what a user or attacker can do |

## Known gaps

- **Prompt injection is not solved.** Standing grants remain exfiltration channels by design (row L737).
- **Overlay tests run on the Pixel only.** The emulator cannot install a `SYSTEM_ALERT_WINDOW` attacker in the drive.
- **Partial-occlusion taps** (`FLAG_WINDOW_IS_PARTIALLY_OBSCURED`) are not filtered per widget. `setHideOverlayWindows`
  covers them while a card shows.
- **Play policy is unverified** until the owner reads the pages.
- **If W4 is no-go**, the engine risk stays open until Phase 11.

## Architecture spec updates

At phase end; none is made now.

- §7.1 L250–251 and §8 L677: the measured cost, the decision, and "provisional until the Pixel run". L677's "measured
  in Phase 1" is corrected.
- §7.3 L339 and §9 L732: per the W4 decision.
- §7.3 L360 and §9 L743: MCP asks by default; read-only auto-allow is opt-in and pinned.
- §7.8 L561, L572: extension tests run in an isolated process.
- §9: the re-assessment column and rows N1–N13.
- §10 L772–780: the eight classes and the Phase 11 property rule.
- §11 L850–855: W1–W17 in summary.
- §12 L861: OD-17's backup moves from Later to done.
- §14 L934: the default request and byte caps.
- `CLAUDE.md` (owner's call, Q7): the post-release data policy.

## Left to the planner

- **Build order** (not the priority order): (1) the `core/runtime` crate split and W1; (2) the W4 probe and its
  measurement, run as soon as `RemoteFactory` turns a turn; (3) class A and B tests written red, then W3's fixes;
  (4) W5, W7, W9, W13, W14; (5) Part B if go, then class E in split mode; (6) classes C, D, F, G, H; (7) W8, W10,
  W11, W12, W15, W16. Milestone runs come after (1), after the W4 decision, and at phase end.
- Whether W1's job pre-sends its modules or serves them over frames.
- Frame format details and caps; whether the convert, codemode and runtime children share one frame crate.
- The exact arming delay (C2 sets 600 ms; the planner may tune it between 500 and 800 ms after a feel test).
- The `deny.toml` license allow-list, once the owner picks a license (W15).

## Open questions

Each question has a recommended ruling. "Fable" notes agreement or the reason for departing.

**Q1. Which key signs public releases?**
- **Ruling:** a new key made and held by the owner, never v1's committed one.
- **Fable:** agrees (`FABLE#2`). It does not mention that v1's keystore is public, or developer verification, both of
  which make custody stricter.

**Q2. Where are release builds signed?**
- **Ruling:** on the owner's machine. A GitHub Actions workflow is the alternative if the owner prefers it. Never in a
  cloud session.
- **Fable:** silent on this.

**Q3. Is the package id open?**
- **Ruling:** no. OD-10 fixed `app.pidroid`. Only the `.dev` suffix goes.
- **Fable:** listed "the final applicationId" as open. That departs from OD-10.

**Q4. ChatGPT and other sign-ins that do not use PiDroid's own client id.**
- **Ruling:** the identity field and a release allow-list the owner fills (W5). Debug and owner builds keep all
  methods. This follows the owner's direction to match pi-ai (2h rulings L126–133) without shipping account risk to
  strangers by default.
- **Fable:** agrees on the risk (`FABLE#4`, MUST). It offered "own id or compile out". This ruling adds a third
  option, explicit owner acceptance per method, because the owner has since asked for pi-ai parity.

**Q5. Does the full split (Part B) ship in Phase 4?**
- **Ruling:** yes if the measurement says go (thresholds above). Otherwise it is deferred with a hard deadline before
  Phase 11.
- **Fable:** agrees on the direction (`FABLE §3`). It departs on two points:
  - Part A is not "small" because the codemode child exists. It needs the runtime crate split (W1, Cost).
  - The bands are 50/100 ms on the emulator against the spec's 100 ms guideline, where Fable proposed 50/150 ms.
    Above 100 ms the Pixel decides, as Fable also says.

**Q6. Spend cap defaults.**
- **Ruling:** 300 requests and 100 MiB a day, stated at first run.
- **Fable:** proposed 200 requests and 100 MiB. This design agrees on bytes, the real cost proxy. One agentic task can
  take 50 or more requests (codemode, tool loops), so 200 would stop a power user after about four tasks a day.

**Q7. Post-release data policy.**
- **Ruling:** freeze the formats at release and use forward migrations afterwards. The owner changes `CLAUDE.md` at
  release. Build OD-17's version-triggered backup now.
- **Fable:** agrees on the backup (`FABLE#12`, CHEAP). It does not raise the end of the pre-release policy, which this
  design treats as the larger decision.

**Q8. A cut diff on the install card.**
- **Ruling:** an explicit, armed "Install without seeing N lines" (W14).
- **Fable:** would refuse the install. Install control is integrity, not security (`SPEC` L336), and a refusal blocks
  legitimate large extensions (vendored code). An explicit acknowledgement keeps the hidden part visible without
  forbidding it.

**Q9. Release channel.**
- **Ruling:** Obtainium for v2.0. Play is reviewed and not pursued. Revisit before Phase 11, which makes the
  code-loading question harder.
- **Fable:** agrees (`FABLE#9`).

**Q10. New MCP server default.**
- **Ruling:** "Ask before every tool", with opt-in read-only auto-allow pinned to the digests the user saw. Phase 5
  D17 relies on this.
- **Fable:** raised it as an open question (`FABLE#3c`). This design decides it, in the direction Fable leaned.

**Q11. Overlay and arming.**
- **Ruling:** a 600 ms arming delay, `filterTouchesWhenObscured`, and `setHideOverlayWindows` while a card shows.
- **Fable:** agrees on the fix (`FABLE#5`). It rated likelihood low to medium. Android 12+ already blocks full
  occlusion by opaque overlays, so the remaining case is mainly a card that appears under the user's own tap, which
  arming fixes.

**Q12. Lost device.**
- **Ruling:** accepted, with no app lock, and written in Known limits.
- **Fable:** agrees ("probably accepted").

## Where this design departs from Fable

1. **Part A's cost** (Q5): the ext-test job needs the bundle and the shims, so it shares Part B's crate split.
2. **The package id is decided** (Q3, OD-10). Fable did not mention developer verification or v1's public keystore
   (Q1).
3. **The split thresholds** (Q5): 50/100 ms on the emulator, then the Pixel, against Fable's 50/150 ms.
4. **The spend cap** (Q6): 300 requests where Fable had 200.
5. **The cut diff** (Q8): explicit acknowledgement where Fable would refuse.
6. **Sign-in identity** (Q4): a per-method owner allow-list, because of the owner's later direction.
7. **Additions Fable missed:**
   - the Once-versus-1-hour card mismatch (single-path-approvals L51–52);
   - the end of the pre-release data policy (Q7);
   - license and notices (W15);
   - release-manifest checks beyond symbols (W9);
   - arm64-only releases and minify (W2).

## Owner items

1. **Release key:** create it, keep two offline backups, and choose where signing happens (Q1, Q2). Send the
   certificate's SHA-256 for `README.md`.
2. **Developer verification:** register `app.pidroid` with the release key, as a full, limited-distribution or
   open-source registration (W2 step 4).
3. **Sign-in identities:** confirm the OpenAI SIWC program (2h owner item 1), and name which `other_product` methods
   (2j) a public release may list (Q4).
4. **License:** pick one (W15). It also gates the open-source SIWC route.
5. **Play pages:** read and confirm checks 1–8 of the Play-policy review; the decision on the channel (Q9).
6. **Privacy policy URL:** needed for client registrations (W5; Phase 5 owner item 1), and for Play if ever chosen.
7. **Post-release data policy:** confirm Q7 and edit `CLAUDE.md` at release.
8. **Pixel:** run checklist item 38 (the split's `perf` suite) and the overlay checks (class B).
