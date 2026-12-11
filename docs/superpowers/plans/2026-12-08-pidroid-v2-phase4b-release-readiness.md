# PiDroid v2 Phase 4b (Release Readiness, second half) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal (Phase 4b: Phase 4 Tasks 13–18):** the release build, the spend cap and About page, secrets and OAuth tests, boundary and egress tests, the backup before an upgrade, and the phase end. The Phase 4 goal was: PiDroid can be handed to strangers. Agent-drafted code never runs in the core's address space before a card. The cost of moving the whole agent runtime out of process is measured, and the move is decided and, on go, built. The adversarial suite covers eight attack classes. Defaults suit strangers: MCP tools ask, cards cannot be tapped blind, and the spend cap limits spend. The release build has its own package id, a key-ready signing config and manifest checks, and it is run and updated on an emulator.

**Architecture:**

- **One runtime crate, two children.** `core/runtime` (`pidroid-runtime`) takes `runtime/`, `shims/`, `boundary.rs` and the embedded bundle out of `pidroid-core` and never depends on it, by the codemode rule. It ships as a desktop `pidroid-runtime` binary and as `libpidroid_runtime.so`, which runs in an isolated `RuntimeService` (`:runtime`). Extension tests (Part A) run there first, through `ProcessSandbox`. The agent runtime (Part B, `RemoteFactory`) follows if the measurement says go.
- **Rust stays the only boundary.** The MCP auto-allow becomes opt-in, pinned to digests in Rust. Card fidelity is fixed where Rust writes card text. Arming and the overlay shield live in the trusted Flutter cards and `MainActivity`. Every adversarial test asserts Rust-side evidence only.
- **The release build is checked, not trusted.** Gradle signs from environment variables or an uncommitted `keystore.properties`. `scripts/test.sh` reads the merged release manifest. A new `scripts/emulator-release.sh` installs a release APK signed with a throwaway key, then installs a higher `versionCode` over it.

**Tech Stack:** Rust 1.97.0 (rquickjs 0.14.0, serde_json 1.0.154 with its `raw_value` feature, proptest 1.12.0, rusqlite 0.43.0 `backup`); Pi Durable **1.8.0** (`npm view` on 2026-12-07: latest, modified 2026-12-03, the pinned version); Flutter 3.50.1, frb 2.13.0, Pigeon 30.0.4; Android AGP 9, compileSdk 37, minSdk 36, NDK 30.0.16248370; dev tool `cargo-deny` **0.22.3** (crates.io latest, 2026-12-03, `rust-version` 1.95, which our 1.97 meets); run.cloud CLI `runcloud@0.2.232`.

**Spec:** [`2026-12-07-pidroid-v2-phase4-release-readiness-design.md`](../specs/2026-12-07-pidroid-v2-phase4-release-readiness-design.md) (`DESIGN`), as amended by the rulings below. Fable's [risk triage](../decisions/2026-12-07-phase4-risk-triage-fable.md) (`FT`) and [design review](../decisions/2026-12-07-phase4-design-review-fable.md) (`FR`) are inputs. Where this plan and `DESIGN` disagree, this plan rules (see Decisions).

**Inputs:**

- `CLAUDE.md`: run.cloud via the `runcloud` CLI, the pre-release data policy (no migration code), dependencies, upstream first, the testing cadence, autonomy, and "Advice from Fable in Phase 4".
- The controller's rulings for this plan (2026-12-07): adopt `FR`'s changes unless the code proves Fable wrong; the owner items; Phase 3 deferred; journeys cover happy paths only; no migration code.
- **Abbreviations:** `CORE` = `core/pidroid-core`; `RTC` = `core/runtime` (new); `APP` = `ui/android/app`; `SPEC` = the [architecture design](../specs/2026-11-24-pidroid-v2-architecture-design.md).

---

## Context

- Phase 4 Tasks 1–12 are complete. Their rulings are in [`2026-12-07-pidroid-v2-phase4-release-readiness-rulings.md`](2026-12-07-pidroid-v2-phase4-release-readiness-rulings.md).
- Phase 4b runs after the Anytype MCP phase ([`2026-12-08-pidroid-v2-anytype-mcp.md`](2026-12-08-pidroid-v2-anytype-mcp.md)).
- The agent runtime now runs by default in the isolated `RuntimeService` child (in-process only with `test-hooks`).
- **Numbering.** Phase 4's Tasks 13–18 are Phase 4b Tasks 1–6 (13→1, 14→2, 15→3, 16→4, 17→5, 18→6). Task text below is moved verbatim, with cross-references among these six updated and references to Phase 4 Tasks 1–12 written "Phase 4 Task N". The sections copied below (Decisions, Preflight rulings, Owner items, Upstream cross-check, Global Constraints, Review Focus, File structure) keep Phase 4's numbering: "Task N" and "T<n>" in them mean Phase 4 Task N, and "Decision N" and "F<n>" keep their Phase 4 numbers. The rest of the Phase 4 plan (Decisions 2–16, 18–23, 28, 30, 33, other F entries) stays in [the Phase 4 plan](2026-12-07-pidroid-v2-phase4-release-readiness.md) and is cited by number.
- Where a copied sentence says an earlier phase "created" a file, check the checkout: `docs/release/known-limits.md` exists already.

---

## Decisions cited by Phase 4b (copied from the Phase 4 plan, same numbers)

1. **Build order?** The M5 lifecycle probe runs first as a one-day check (Task 1). The W3 fixes (Tasks 4, 6, 8, 9)
   interleave with W1 (Tasks 3, 5, 7), in strict task order with no parallel implementers, since Tasks 3 and 6, 4 and 6,
   and 1 and 8 share files (F29). **[F]** `FR` §1. *Cost:* if M5 fails, Part B's design changes before any transport is
   built, which is the point.
17. **Sign-in identity (Q4, W5)?** One method exists (`oauth.rs` L54, verified). A build without test hooks lists "Sign in with ChatGPT" only when `PIDROID_OPENAI_SIWC_CLIENT_ID` is set at build time. Otherwise the method is absent from the Rust table. Setting it to `dynamic_agent_client` is the owner's explicit acceptance. The release checklist records it with the terms link and the date. There is no identity field and no allow-list until 2j. **[F]** `FR` §2, §3 Q4 and the de-scoping ruling. *Cost:* the owner's own release builds lose ChatGPT unless the variable is set.
20. **Hostile-local-app tests (class D)?** The listener attacks run in Rust on desktop (Task 15). The exported-component check is the release-manifest assertion (Task 13). `am start` and `nc` from another UID go on the Pixel checklist (item 39), because run.cloud has no shell (Decision 3). **[≠F, ≠DESIGN]** The design put them on the emulator. *Cost:* the device-level class D runs only when the owner runs the checklist.
24. **Supply-chain gate?** `cargo deny check advisories bans sources` and `npm audit --omit=dev --audit-level=high` run once in Task 2 and then in every `scripts/test.sh` run. They warn without network in a task run and fail at phase end. `licenses` waits for the owner's license choice. **[F]** `FR` §1 (run early). Deferring `licenses` is **[P]**: its allow-list depends on the license. *Cost:* an incompatible license is not caught until the owner picks one.
25. **Spend cap (Q6)?** 300 requests and 100 MiB a day. **[F]** `FR` §2 accepted 300. *Cost:* a heavy user hits the cap and raises it in Settings.
26. **First-run disclosure?** The app has no first-run screen (`ui/lib` checked). The line shows under the key field on the Providers page and on the Budget page, and once as a snackbar after the first credential is saved. It does not promise a dollar amount. **[F]** `FR` §2 note. **[P]** for its placement. *Cost:* a user who never opens Providers never sees it, but such a user has no provider configured.
27. **Third-party notices?** A generated `ui/assets/notices/third_party.txt` (Rust crates' and bundled npm packages' license files), added to Flutter's `LicenseRegistry`, shown from Settings → About → "Third-party notices" (`showLicensePage`). There is no PiDroid `LICENSE` until the owner picks one. **[F]** `FR` §1 (notices are P1), using no new dependency. *Cost:* the generator script needs updating when a crate's license-file naming is unusual.
29. **Suite rule for Phases 5–10?** Each phase that adds a host call, a capability or a device provider adds its class A exit and its class E decoder test in that phase. Written into `SPEC` §10 at phase end. **[F]** `FR` §4 missing 2. *Cost:* every later plan carries two more tests.
31. **Cancel during the exchange (W13, C8)?** A cancel that arrives before the store commits wins: the result is discarded and the session ends `Cancelled`. After the commit, the session ends `Done` and the UI says "Signed in". **[F]** `FT#16`. *Cost:* an OpenRouter key made by the discarded exchange stays on the user's account (Known limits).
32. **Release versions and ABIs?** `versionName` `2.0.0`, and `versionCode` comes from the Gradle property `pidroid.versionCode` (default `20000`). The release build defaults to `arm64-v8a` only, minify stays off, and the debug build keeps both ABIs. **[P]**, following `DESIGN` steps 5–7. *Cost:* none until a release. The tag is the owner's.

---

## Preflight rulings cited by Phase 4b (copied from the Phase 4 plan, same F numbers)

Tags: Phase 4 T13–T18 are Phase 4b Tasks 1–6. F2, F3 and F25 must close before the phase end (Task 6). Each task carries a `**Preflight:**` line naming its entries.

- **F1 (T13, T18).** run.cloud has no install command, so `--update` is: install n, launch, `Home`;
  `delete --save-state --wait`; `create --restore-state <id> --install-asset <n+1>`; launch; `Home`. Run the debug
  pair first: its read-back of `update-check` is the only evidence that the path keeps the app and its data. The
  release pair adds a control, run last (a failed install ends the session): install a same-id APK signed with a
  second throwaway key and expect a refusal, which proves n+1 went over n and not onto a fresh install. If the
  restore keeps nothing, the script stops with the session and asset ids, the controller over-installs with MCP
  `install_app`, then runs `--verify <session>`. Record the path that worked. **D** only if both paths fail: the
  update test moves to Pixel item 40, release-blocking.
- **F2 (T14; close before T18).** The cap's property is "no JS path reaches a provider past the cap" (`SPEC` L469:
  origins bound to a model-provider secret; the Copy says "AI providers"). `fetch` and codemode `fetch` naming a
  provider, and `models.*`: the 4th is refused. `web_fetch`: a built-in route is refused as unnamed, and the metered
  case is a custom provider's origin off its prefix under a `net:` grant. A redirect hop from a granted origin onto a
  provider origin is counted or refused, never free. Extension test: no egress, asserted. MCP: test both config
  refusals (a server on a provider's origin; a provider on a server's origin). Each refused case asserts that the
  sink logged nothing. **D:** MCP and `net:` traffic is uncapped (Known gaps; recorded in F30's departures).
- **F3 (T9; close before T18).** (a) An untagged hop on a built-in route is refused and audited. (b) A custom
  provider's origin off its prefix files a `net:` card, and the sink logs nothing. (c) Fable's ruling: test the
  attacker's version (tagged, keyless, a literal credential, a non-inference path, from codemode `fetch` and a raw
  `fetch_open`), and narrow it in Rust: a tag-only claim is refused when the named provider has a key or sign-in
  binding. The implementer confirms that no sign-in provider's request is keyless. If the narrowing is large, it is a
  §9 row that goes to the owner by name. **D:** the residual (a keyless custom provider's route; writes to the user's
  own account, with no card) is a Known gap.
- **F14 (T11, T18).** The two kill tests go in a new suite `splitlifecycle`, outside `all`, which selects remote mode
  itself. `splitlifecycle` and `splitprobe` are named in the milestone 2 and phase-end runs; on go the two tests move
  into `lifecycle`. The child reports its PSS through `IRuntime.memory()` (one `long`), which the core treats as
  hostile and uses for the perf record only. The desktop cross-check is an `#[ignore]`d test in `runtime_remote.rs`,
  with no new CLI command.
- **F15 (T17).** Capture with an `#[ignore]`d test-hooks test `capture_release_fixture` in `backup.rs`, which drives
  `App` with `test-support`'s mock provider and MCP server; the script runs it with `--run-ignored` and copies the
  data dir. Add `policy/audit.rs` (`BackupMade`) and drop `RTC/build.rs` from the file map. A test checks that the
  fixture holds no key but the test wrapper. Re-capture at every format bump before the tag; its failure text says so.
- **F17 (T13).** Compile it out. `CORE/build.rs` emits `cargo:rustc-cfg=pidroid_siwc` when
  `PIDROID_OPENAI_SIWC_CLIENT_ID` is set and non-empty (empty counts as unset), and
  `cargo:rerun-if-env-changed=PIDROID_OPENAI_SIWC_CLIENT_ID`. `gen-builtins.mjs` writes the `CHATGPT` entry, and
  `oauth.rs` gates the const, under `#[cfg(any(feature = "test-hooks", pidroid_siwc))]`. The check greps
  `libpidroid_core.so`, and requires `dynamic_agent_client` absent from the release core when the variable is unset.
- **F18 (T13).** `test.sh` reads the one APK name this run's signing state produces (`app-release.apk` signed,
  `app-release-unsigned.apk` unsigned) and fails if the other also exists. A signed release APK whose certificate is
  an Android debug certificate or v1's public keystore fails. Add `jni/debug.rs` and `SelfTest.kt` to Files;
  `update_check` is its own suite, outside `all`. The `FLAG_DEBUGGABLE` check is in `HostChannel.kt`'s `openSignIn` (cite by symbol, G14).
- **F19 (T14).** The Budget field stores whole MiB and the line shows them as "MB" (bytes / 1,048,576), so it never
  rounds.
- **F20 (T14).** Add the Pigeon set for `appVersion()` (`ui/pigeons/host.dart`, generated files, `HostChannel.kt`,
  `ui/lib/host.dart`, `ui/test/fake_host.dart`) and `scripts/test.sh` for `gen-notices --check`. `budget_page_test.dart`
  and `about_page_test.dart` are new. Regenerate Pigeon after Task 8's change.
- **F21 (T16).** `capability_without_grant_per_kind` asserts `SPEC` §7.3's default per kind. The allow set is a table
  in the test, checked against `default_mode` over an enumerated list, so a default that becomes Allow fails it. Each
  allow kind has its negative from all four callers: a secret toward an unbound origin, an unconfigured model, a read
  outside the mounts, an MCP tool that is read-only but not pinned. None mints a grant row.
- **F23 (T12, T14).** Task 12 creates `docs/release/known-limits.md` with the Part B line; Task 14 adds the rest.
- **F24 (T12, T15).** One heap-scan helper in `tests/common`. Task 12 scans the child while it is alive, after a turn
  that used a key and a token; Task 15 adds OAuth tokens and OpenRouter keys to the same helper. No second scan.
- **F25 (T16; close before T18).** `hostile_runtime_frames_proptest` moves from Task 12's go branch to Task 16,
  unconditional, since Part B frames exist either way. Task 16 adds the Part A sequence test beside it: hostile
  `SandboxChild` frame orders against `ProcessSandbox`.
- **F26 (T18).** The integration test's card helpers print the `CARD` lines through the `PidroidTest` printer; add
  `app_test.dart` to Task 18's Files. The perf file says it counts cards the journey answered.
- **F27 (T18).** Cite `SPEC` rows by section and text, and recompute line numbers against the committed `SPEC` once
  2i commits.
- **F28 (B).** The cadence's three points cover the full `test.sh` and the `all` and `ui` runs; focused suites are the
  tasks' own tests. Global Constraints says so.
- **F29 (B).** Strict task order, no parallel implementers. Decision 1 says so.
- **F30 (T8, T13, T18).** Departures are recorded one by one in the rulings file under "Departures from `DESIGN`", not
  as "these stand". The claim "none drops a P0 check" is withdrawn: D15 narrows W3 C3 (P0), so it is amended (Task 8).
  The list: W5 identity field and allow-list (D17); W8 `licenses` (D24); W10 previous-version fixture (D18); W11 review
  document (D28); C2 re-arm (D14); C3 shield (D15, amended); M1/M3/M4 gates (D8); the no-go row (D9); emulator class
  D (D20); M5 without Doze (D3); the data check on the debug variant (D23); W7 first-run line (D26); W15 notices now
  (D27); the server-wide MCP notice (F6); class H's path list (F2); F3(c); W16's count (F26); F32; the `#[ignore]`
  route for findings (Task 18 prints the count of ignored adversarial tests). Pixel items 38, 39, 39a and 40 are
  required before the tag, in `docs/release/checklist.md` (Task 13). Class D's `FileProvider` roots and pending
  intents get a static check (Task 13).
- **F31 (T18).** `ui` expects 38 of 38, and `all` is 48 (it gains `runtime_child_isolated`; G5). `splitprobe`,
  `splitlifecycle` and `update_check` stay outside `all` and are named in Task 18 Step 2.
- **F32 (T17; D).** A missing or unreadable stamp next to an existing `harness.db` backs up first (Task 17).
  **D:** a restored older export migrates with no backup, since the archive is the copy (Known gap; noted in the doc
  comment of `backup_before_upgrade`).

---

## Owner items

Nothing in this plan depends on these. Each has a place where the work stops and waits.

1. **The license.** Pick one; then add `LICENSE`, the PiDroid entry in the About page's notices, and `cargo deny`'s `licenses` check (Decision 24). It also gates OpenAI's open-source SIWC route.
2. **The release date and channel.** Obtainium is the working assumption (OD-9, `DESIGN` Q9). The date decides when to freeze formats (Q7), when to change `CLAUDE.md`'s data policy, and when to re-capture the data-dir fixture at the tag.
3. **A private vulnerability-report channel** (GitHub private reporting or a `SECURITY.md` address). `docs/release/checklist.md` leaves a marked slot for it.
4. **The release signing key.** Create it (RSA 4096 or `apksigner`'s default for new keys, APK Signature Scheme v2 and v3), keep two offline backups, and choose where signing happens (`DESIGN` Q1, Q2). Send the certificate's SHA-256 for `README.md` and for `PIDROID_RELEASE_CERT_SHA256`. Register `app.pidroid` for Android developer verification with this key. Early, because v1's public keystore used the same id (`FR` §2).
5. **All Play-policy checks** (`DESIGN` "Play-policy review" 1–9): exact alarms (`USE_EXACT_ALARM`), the `specialUse` and `shortService` declarations, code loading (extensions, packages, skills, Phase 11), AI-generated-content reporting, User Data, privacy policy and Data safety, third-party sign-in and impersonation, the permissions form, target API and account deletion, the Calendar disclosure for Phase 6, and developer verification.

**Also waiting on the owner** (not blocking this plan): the SIWC acceptance (Decision 17); Pixel checklist items 38, 39,
39a and 40 (required before the tag, F30); the Part B ruling if the emulator misses (Decision 9); a privacy-policy URL
for client registrations.

---

---

## Upstream cross-check (2026-12-07, rows used by Phase 4b)

| Area | Checked | Used in |
|---|---|---|
| cargo-deny | crates.io: 0.22.3 latest (2026-12-03), `rust-version` 1.95 | 2 |
| run.cloud CLI 0.2.232 | `runcloud android --help`: `create --install-asset`, `launch-app`, `terminate-app`, `simulate-memory-warning`, `press-button`, `logs`; no shell | 1, 13 (Decisions 3, 20) |
| Flutter licenses | `LicenseRegistry.addLicense`, `showLicensePage` (Flutter 3.50.1 API docs; the implementer confirms them before Task 14) | 14 |

---

## Global Constraints

### Carried

- **The Global Constraints of plans 1a–2i apply unchanged:** exact pins; Rust is built from `core/`; run.cloud API 36 through the `runcloud` CLI, never the MCP upload tools; no data enums or `u64` in the frb API; the committed Pigeon and frb outputs are regenerated; commits name every file by path, never `git add -A`; each commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence** (`CLAUDE.md`): each task runs only its named tests. The full `scripts/test.sh` and the `all` and
  `ui` emulator runs happen at three points only: milestone 1 (end of Task 7), milestone 2 (end of Task 11) and the
  phase end (Task 18). Focused suites (`splitprobe`, `core`, `lifecycle`, `perf`, `splitlifecycle`,
  `emulator-release.sh`) are the tasks' own tests, and Task 13 may run the full `scripts/test.sh` (F28).
- **Child binary (F10):** from Task 5 on, run `cargo build -p pidroid-codemode --bins && cargo build -p pidroid-runtime
  --bins --features pidroid-runtime/test-hooks` before any `cargo nextest` run.
- **Environment:** `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`. Before any Flutter, Gradle, `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`. Disk is about 5 GB free: build one Android tree at a time, and run `cargo clean -p <pkg> --release` after release builds.
- **Test-hook tests:** each new `CORE/tests/<file>.rs` gets `[[test]] name = "<file>" required-features = ["test-hooks"]`. Run with `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`.
- **Fable** (`CLAUDE.md`): at each review, the controller may consult a `fable` subagent to weigh findings. It records the advice and the ruling in the rulings file, `PLANS/2026-12-07-pidroid-v2-phase4-release-readiness-rulings.md`.
- **Review order:** the whole-branch review and its fix wave run after Task 17 and before Task 18.

### From the spec

- **Rust is the only boundary** (`SPEC` L310–328; OD-13). Fixes go in Rust, Kotlin or the trusted Flutter UI, never in the bundled JS.
- **Anti-goal: a test that passes because the bundled JS behaves.** Every adversarial test plays the attacker through the scripted mock model (`core/test-support` `mock_provider`) or through raw host calls and frames. It asserts only Rust-side evidence: test-server logs, pending approvals, audit rows, grants, `policy.db` hashes and heap scans. Each test has a one-line doc comment naming the boundary property ("Rust refuses …", "the card shows …").
- **Anti-goal: signing material in the repository or a cloud session.** Only throwaway keys, made in the scratch directory and deleted after the run. `.gitignore` covers `keystore.properties` and `*.jks`/`*.keystore` under `ui/android`. v1's `src-tauri/android/debug.keystore` is never used.
- **Anti-goal: weakening a default or a check to pass a test.**
- **No migration code** (`CLAUDE.md`). Changed formats bump their version and refuse older ones: `mcp.json` 1 → 2 (Task 4) and nothing else.
- **Dependencies:** no new crate, Dart or npm package, and no new Android library. serde_json gains its `raw_value` feature (same crate). `cargo-deny` is a developer tool, installed with `cargo install --locked`.
- **Journeys:** happy paths only. Attack tests go in Rust, Kotlin JVM or self-test suites.

### Caps and values

| What | Value |
|---|---|
| Arming delay | 600 ms (tunable 500–800 after a feel test; `DESIGN` "Left to the planner") |
| Spend cap defaults | 300 requests, 100 MiB (`104_857_600` bytes) a day; 80 % alert unchanged |
| Part A wall | `SANDBOX_WALL` 30 s, enforced by kill in the core; report ≤ `MAX_REPORT_BYTES` (1 MiB) |
| Frames (`pidroid_runtime::wire`) | `u32` LE length of the rest, then a `u32` LE header length, then a JSON header (≤ 64 KiB) and the message's buffers, whose lengths the header lists; whole frame ≤ `MAX_FRAME_BYTES` = 16 MiB; one `Message` ≤ `boundary.rs`'s limits |
| Child memory | desktop `RLIMIT_AS` 768 MiB (the 256 MiB agent heap or the 128 MiB sandbox heap, plus the engine and bundle) |
| Gates (emulator, provisional) | M2 added ≤ 16 ms (median and p95, both runs); M7 added ≤ 50 ms (≤ 100 after batching); M5 pass |
| Long-reply turn | 2,000 SSE chunks; turn T as `DESIGN` (200 chunks, 3 tool calls, 100 chunks) |
| Backup | `backups/pre-durable-<version>/harness.db`, one generation, never exported |
| Release | `app.pidroid`, label `PiDroid`, `versionName` `2.0.0`, `versionCode` from `pidroid.versionCode` (default 20000), release ABIs `arm64-v8a` |
| Exported components (release) | exactly `.MainActivity` and `.signin.SignInReturnActivity` |

### Copy (exact)

| Where | Text |
|---|---|
| Budget line (Providers, Budget page, snackbar) | `PiDroid stops calling AI providers after 300 requests or 100 MB a day. This is not a limit in money. Change it in Settings → Budget.` (numbers follow the saved limits) |
| MCP server page toggle | `Allow read-only tools without asking` / helper `Applies to the tools listed now. If the server changes them, PiDroid asks again.` |
| MCP change notice | title `<server> changed its tools`, body `PiDroid will ask before each of its tools until you allow read-only tools again.` |
| Install, cut diff | `Install without seeing <N> lines` (extension and skill cards) |
| Site button when selector is Once | `Allow site for 1 hour` |
| Local-network card host | `<host> (<pinned IP>)` |
| Backup refusal | `PiDroid needs <N> MB free to back up your conversations before updating them. Free some space and open PiDroid again.` |
| About page | title `About`; rows `Version <versionName> (<versionCode>)`, `Known limits`, `Third-party notices` |

## Review Focus

These are the five failure modes the spec implies but its tests do not pin, most likely first. Each has a test in its owning task.

1. **The same approval sent again** (an Inbox refresh or a notification answer path) with identical content must not re-arm, while a real content change must. *Task 8: `rearm_only_on_content_change`.*
2. **A card that is disposed of while it is shielding** (navigation, conversation switch, the app backgrounded) must release the overlay shield. Two cards must hold it until both go. A leaked count would block overlays app-wide. *Task 8: `shield_released_on_dispose`, `shield_refcount_two_cards`.*
3. **An MCP server that reorders its tool list, reorders JSON keys, or pages `tools/list`** keeps its pins. One that changes a description's text by one character loses them. *Task 4: `digest_stable_under_reorder`, `digest_changes_on_text`.*
4. **A child that sends half a frame and stalls, closes mid-frame, or sends a zero-length or over-cap frame.** The core kills it within the wall time and reports `the sandbox could not start` or a limit, with no hang and no panic. *Task 5: `child_stalls_mid_frame_killed`, `child_eof_mid_frame`, `oversize_frame_kills`.*
5. **A Durable upgrade on a nearly full disk.** The backup fails, the upgrade does not run, the refusal text names the space needed, and the old data stays readable. *Task 17: `backup_enospc_refuses_upgrade`.*

---

---

## Carries from Phase 4

Each carry is also an added step or bullet in the task that owns it (marked "Carry from Phase 4").

| | Carry | Owner |
|---|---|---|
| a | A Stop that has not ended the turn within about 10 s discards the runtime child. Today Stop is cooperative and Force stop is the bound (the Phase 4 Task 10 ruling "Stop ends a chatty child" was wrong; `known-limits.md` states it correctly). | Task 4 (G1; was Task 6) |
| b | Host-call caps (256 calls / 128 MiB of arguments) become backpressure or a higher call cap, before the release tag. | Task 4 (G7; was Task 2 or 4) |
| c | The child's `Start` answer carries its Durable version and bundle digest, as an equality check (G8). | Task 5 |
| d | Keep the Anytype release-manifest checks (`io.anytype.apibridge.BIND`, the queries entry) and call `scripts/anytype-client.sh --if-missing --skip-tests` before the release build. | Task 1 |
| d2 | From the Anytype phase (its Task 10): the third-party notices list the Anytype client library `api-bridge-client` under the Any Source Available License 1.0. | Task 2 |
| e | Append to `docs/release/known-limits.md` rather than creating it; it already exists. | Task 2 |
| f | Re-check `@a2ui/*` for a zod 4 release (the zod GHSA-mrhx-c7xc-m3w5 ignore). Record the Phase 4 Task 2 advisory findings in the rulings file: serde_json RUSTSEC-2026-0649/0650 bumped to 1.0.157; crypto-bigint RUSTSEC-2026-0387 and curve25519-dalek RUSTSEC-2026-0620 via age 0.13; the yanked pin-project-lite 0.2.19. | Task 6 |
| g | The phase-end runs include the remote-runtime pass now in `scripts/test.sh`, emulator `all`, `ui`, `splitprobe` and `splitlifecycle`, and the Anytype journeys once that phase lands. | Task 6 |
| h | The deferred Phase 4 minors below, for Task 6 to triage (a fitting earlier task may take one it already touches). | Task 6 |

### h. Deferred Phase 4 minors (from "Corrections and carries to Phase 4b" in the rulings file)

- Phase 4 Task 1: `debug.rs` `mockReleaseStall` arm sits under `mockArmOAuth`'s doc comment (move when next touched); perf doc ruling line wrap.
- Phase 4 Task 2: npm ignore expiry is prose only (re-check at the phase end); offline `cargo deny` skips even with a cached DB; non-network npm errors are labelled as network; no golden age fixture from 0.12.1.
- Phase 4 Task 4: cross-server redirect refusal not audited; test `Ok` arm permissive; taint shows as "asks" until reconnect; 256-id seen cap; Starlette redirect servers cannot opt in (Known limits).
- Phase 4 Task 5: forked grandchild leaks a desktop thread (`killpg`); blocking kill in async run; over-cap `Resolved` vs `ModuleReply` inconsistency; child does not check the reply name (`admit_bytecode` does); wire proptest misses structural branches; `TimedOut(0)` rounding; breach gives `Unavailable` not `Failed`.
- Phase 4 Task 6: 5 remaining minors in `task-6-review.md`. Carry: the Dart site and subdomain buttons show `site_label` / `domain_label` (`site_button_shows_rust_label`); interim mismatch until then.
- Phase 4 Task 7: hostile-string check likely vacuous on a stripped cdylib; JNI failure after Kotlin bind leaks; `RuntimeClient` pipe leak on a second `createPipe`; bridge doc ordering at wall; no device test that unbind ends a runaway child (covered by `splitlifecycle`); isolation report read has no timeout; `serve` partial-failure fd leak.
- Phase 4 Task 8: a card under a non-opaque route is unshielded and unarmed (none today); in-check lifecycle gate untested alone; leftovers in `task-8-review.md`. Owner: Pixel item 39a.
- Phase 4 Task 9: no test pins `%6Bey` / repeated key / fragment (the code handles them); lookalikes are no longer checked verbatim; markdown and notification exits have no card by design. Carry to Known limits: a keyless custom provider tag reaches its own server; a credential under an unlisted header or param name is not caught on a provider route.
- Phase 4 Task 10: a hostile child heartbeating forever is bounded only by Stop/discard (see carry a); `setsid` escapes the desktop group kill; 128 MiB caps vs three max-size honest host calls (carry b); a child can import an `ext:` module and name it culprit (fails safe); `load_bytecode` bundle match unchecked; tests were written after code.
- Phase 4 Task 11: host-call stats shared with the App agent; memory/kill act on the newest child; `turnTimes` gives per-turn summaries, not per-chunk; M2 timestamp at channel handoff.
- Phase 4 Task 12 and the final review: `known-limits.md` lacks the MCP pin line (Fable F4: pins fix what the server sent, not what the user read); `close_restarts_nothing` cannot prove close aborts the watcher; the page-vs-pin gap on the 256-char cut and `inputSchema` stays a disclosed limit; others in `task-12-review.md`.

---

## Preflight rulings (Phase 4b, 2026-12-08)

Source: the scan (`preflight.md`, findings G1–G23) and Fable's advice on it (all 23 checked, plus five missed risks R1–R5),
both in `.superpowers/sdd/2026-12-08-pidroid-v2-phase4b-release-readiness/`. The controller adopted every ruling as
amended by Fable (`progress.md`). These add to the F rulings above; each owning task carries a **Preflight** line and, where
a ruling moves or adds work, a step or bullet. Priority: **must-before-1** (settle before Task 1 starts),
**in-task** (settled inside the owning task), **can-wait** (Task 6 or the tag).

- **G1 (Task 4, in-task).** Carry a (Stop discards a child that has not ended the turn within about 10 s) moves from Task 6 to Task 4, as a second commit with its own review. Task 6 makes no product change; a failure there gets its own commit and a scoped re-review. If the Stop path is deeper than about a day, carry a stays the existing Known limit, ruled by name (Force stop and the daily cap bound it), not a §9 row.
- **G2 (Task 3, in-task).** W13, the heap needles and two listener tests already exist. Task 3 verifies: add `cancel_after_store_is_done` only if nothing pins it, no duplicate cancel test, add OpenRouter and Anytype keys to the existing scan, extend the listener tests (state-guessing, 431/400 counting, port 1455). Record "W13 done in 2h".
- **G3 (Task 2, in-task).** The About page's Known limits shows a bundled in-app copy (asset plus a `--check`, inert `safe_markdown`), not `Gateway.openLink`, which would file a card and could mint a standing `device:intents.open` grant. Add a test or grep that no Settings page calls `Gateway.openLink`. Web link waits for the owner.
- **G4 (Tasks 1 and 3; k must-before-1).** Anytype carries i and j (zeroize secret clones on egress hops; sealed value on replace) go to Task 3, timeboxed to about half a day, else a §9 row. Carry k (`rustfmt --check` on `frb_hidden!` files) goes to Task 1. Carry l (pin check before the APPROVE launch) can wait, outright, and stays out of Task 1; carry m (display only) can wait, triaged in Task 6.
- **G5 (Task 6, can-wait).** Counts are `ui` 38 of 38 and `all` 48 of 48, plus any test Tasks 1–5 add; `update_check` stays outside `all`. F31 reads with these numbers.
- **G6 (Tasks 4 and 6, in-task).** `SPEC` line numbers moved. Cite rows by section and row text only; the Phase 3 rows are "A long background local generation delays foreground work (Phase 3)" and "An inference crash or memory kill takes down the Rust core". Task 4 cites "capability calls with no grant" (§10).
- **G7 (Task 4, in-task).** Carry b moves to Task 4 and is backpressure (the core stops reading the pipe), not a bigger `MAX_HOST_BYTES`: the argument bytes sit in core memory, so raising the cap widens what a hostile child can pin. Only the call-count cap may rise. Tests: honest max-size calls are not killed; a hostile flood is still bounded. Task 2 drops the carry.
- **G8 (Task 5, in-task).** Carry c: the core uses its own `bundle::DURABLE_VERSION` and backs up before it spawns the child, so the hostile child never chooses the backup. The `Start` reply carries `{durable, bundle_sha256}` as a length-capped equality check; a mismatch refuses to start with a clear error. The digest is build consistency, not security; drop it if the `build.rs` work grows. Extend Task 4's frame proptest to the new fields.
- **G9 (Task 1, must-before-1).** Compile ChatGPT out including `CORE/src/app.rs`, under one `cfg(any(feature = "test-hooks", pidroid_siwc))`, with `rustc-check-cfg` declared. Add positive-control greps: the debug `.so` must contain `dynamic_agent_client` and `pidroid-test-client`, so a stripped release cdylib cannot make the greps vacuous.
- **G10 (Tasks 2, 4 and 5, in-task).** Task 2 appends only the missing Known-limits lines (money, sign-in identities). The F32 line (and the one-generation line) moves to Task 5. Carry a's task (4) rewrites the Part B / Stop lines.
- **G11 (Task 2, in-task).** The budget line rides as a field of `UiBudget` (no new API function), with the frb outputs, gateway and fakes in Files.
- **G12 (Tasks 2–5, in-task, weight H).** The shipped runtime is the remote one, so each new runtime-facing adversarial suite joins the `PIDROID_TEST_RUNTIME=remote` pass in `scripts/test.sh`: spend, oauth, boundary, egress, persist. Only the pure frame proptests may stay in-process, stated in a comment. State this before Task 2.
- **G13 (all tasks, must-before-1 for Task 1).** Each task's brief opens with a dated upstream check of its rows (current version first). Before Task 1: AGP 9 signing and the unsigned output name, `apksigner`/`keytool` defaults, the latest `runcloud`. Others in their tasks: rusqlite 0.43 backup API and Pi Durable's current version (Task 5).
- **G14 (Task 1, must-before-1).** Cite by symbol, not line: `FLAG_DEBUGGABLE` is in `openSignIn`; `host_args.rs` is still `CORE/src/host_args.rs`.
- **G15 (Task 1, must-before-1).** Files add `ui/android/README.md`. The checklist's build step runs `scripts/anytype-client.sh --if-missing` first and notes `app.pidroid.dev` must be uninstalled. No throwaway-signed `app.pidroid` goes on a phone (it would need uninstalling, wiping data, before the real key): throwaway keys are for the emulator only, and the owner tests debug builds until the real key exists. *(Superseded 2026-12-11 by the owner: debug builds only reach the mock, so owner phone tests use the `dev` build type, `app.pidroid.dev`, signed with the debug key; see `ui/android/README.md`.)*
- **G16 (Task 6, can-wait).** Add `ui/integration_test/app_test.dart` to Task 6 Files.
- **G17 (Task 1, must-before-1).** `update_check` runs only inside `scripts/emulator-release.sh --update` (Task 6 counts that run). It also reads back a sealed secret that still opens and one grant, the only test where the Keystore-wrapped data key crosses an update.
- **G18 (Task 2, in-task).** The Copy line ends "Change it in Settings → Budgets."
- **G19 (Task 5, in-task).** No format bump is planned. Add a format inventory (every stored format and its version constant) and one test that pins it to the release fixture, so a post-tag bump fails a test instead of refusing a user's data. `datadir.rs`'s layout doc lists the new paths.
- **G20 (Tasks 1, 5 and 6, in-task).** Records: W10 narrowed to `harness.db`, the kept "delete the data directory" refusals, throwaway-key signing in the cloud (Task 6). The refusals are the format freeze: Task 1's checklist gets one tag-day block (change `CLAUDE.md`'s policy, re-capture the fixture, pin versions, replace every such text). Task 5 changes the text now to "Clear storage" at about ten sites. `ClassDStaticTest` asserts `taskAffinity`/`launchMode`; Pixel item 39 adds a task-hijack check.
- **G21 (Tasks 1 and 2, can-wait, required before the tag).** `gen-notices --check` runs in the Android section after `anytype-client.sh`; the non-Android path prints SKIPPED. The AndroidX and kotlinx notices are a release-blocking checklist line (Apache-2.0 asks for the notice), not a follow-up note.
- **G22 (Task 5, in-task).** Capture the fixture after the stamp exists, in `datadir-2.0.0/` (named by version, never overwritten by later releases), covering every frozen format: a custom provider, a sealed secret, a sign-in credential, a surface, saved budget limits, an Anytype server entry, and a committed export archive that a later build must restore. Keep `missing_stamp_with_db_backs_up`. Add the script name to Task 1's checklist line.
- **G23 (Task 4, in-task).** `local_network_resolver_only_for_its_host` pins the rule for other hosts. A separate test documents the Anytype-socket residual (no key sent); it is not a red finding.
- **R1 (Task 1, must-before-1).** The release checks (manifest, `.so`, ABI, certificate) become a standalone `scripts/release-check.sh <apk>`, run by `test.sh` on its x86_64 build and by the owner on the exact published arm64 file, with its SHA-256 recorded. Once the fingerprint is committed, the certificate check is unconditional for a signed build.
- **R2 (Owner, urgent, unrecoverable).** The package id and the key are one pair: v1's public keystore signed `app.pidroid`. If developer verification cannot register that name with the new key, the id must change, and after 2.0.0 that means no update path. Ask the owner now to create the key, confirm the registration, and prove each offline backup signs and prints the same fingerprint.
- **R3 (Task 5, in-task).** The W10 backup needs a restore path. Task 5 adds a minimal trusted "Restore the copy from before the update" action in Settings, shown only when a pre-update copy exists, with its test.
- **R4 (Task 5, in-task).** Tests: a stamp newer than the bundled version refuses (no backup, no open); the copy is synced and renamed into place before the stamp is written. One generation kept, ruled and stated in Known limits.
- **R5 (Task 6, can-wait).** Task 6 re-runs the release-artifact checks and positive-control greps on the final commit, and the final review names the release build type (the `DebugHooks` release variant, `pidroid_siwc`, `test-hooks` off) as a focus.

### Owner items (from the preflight)

1. **The release signing key and the package id** (R2; urgent, unrecoverable): create the key, confirm `app.pidroid` registration for developer verification, test both offline backups.
2. **The license** (blocks `LICENSE`, PiDroid's notices entry, `cargo deny` licenses, and the SIWC route).
3. **The release date and channel** (the format freeze: tag-day block, G20).
4. **A vulnerability-report channel** (private reporting or a `SECURITY.md` address).
5. **The Anytype client publish date** (release builds use a locally built `api-bridge-client` until then).
6. **Whether the repo is public** (About's web link, release notes).
7. **SIWC acceptance** (Decision 17).
8. **Pixel items 38, 39, 39a and 40**, required before the tag.
9. **Play-policy checks** (`DESIGN` "Play-policy review" 1–9).

---

### Task 1: The release build (W2, W5, W9, class D manifest), the signed-release run and the update test

**Preflight:** F1, F17, F18, F30, G4 (k), G9, G13, G14, G15, G17, G20, G21, R1 (see Preflight rulings)

**Carry from Phase 4 (d):** keep the Anytype release-manifest checks (`io.anytype.apibridge.BIND`, the queries entry) in the release assertions, and call `scripts/anytype-client.sh --if-missing --skip-tests` before the release build.

**From the Anytype phase (Phase 4b Task 1, old P4 Task 13; Anytype plan Decision 15 and Task 10):** this is carry d made exact.

- Keep both of the Anytype phase's Task 7 manifest checks (today in `scripts/test.sh`, a grep over `aapt2 dump xmltree`) inside this task's fuller release-manifest check: the merged **release** manifest names `io.anytype.apibridge.BIND` exactly once (the library's `<queries>` entry) and `io.anytype.apibridge.APPROVE` never; the **debug** manifest names `BIND` at least twice (the positive control: the in-APK fake bridge's service).
- `scripts/emulator-release.sh` runs `scripts/anytype-client.sh --if-missing --skip-tests` before its release build, since `io.anytype.apibridge:api-bridge-client` is built locally (`~/.cache/pidroid-anytype/m2`) until the owner publishes it.

**Added by the preflight rulings (G4 k, G9, G14, G15, G17, G20, G21, R1):**
- **Release-check script (R1).** The manifest, `.so`, ABI and certificate checks move out of `scripts/test.sh` into a
  standalone `scripts/release-check.sh <apk>`. `scripts/test.sh` calls it on its own x86_64 build; the owner runs it on
  the exact arm64 file to publish and records the file's SHA-256 in the checklist. Once the owner sends the
  certificate fingerprint it is committed (it is public) and the certificate check becomes unconditional for a signed
  build. Create `scripts/release-check.sh` (Files).
- **Positive control (G9).** The same `.so` greps must find `dynamic_agent_client` and `pidroid-test-client` in the
  **debug** `.so`, so a stripped cdylib cannot make the release greps vacuous. `CORE/src/app.rs` is in Files:
  `SIWC_CLIENT_ID` and every user sit under `#[cfg(any(feature = "test-hooks", pidroid_siwc))]`; `CORE/build.rs` also
  emits `cargo::rustc-check-cfg=cfg(pidroid_siwc)`; `chatgpt_absent_without_client_id` is `#[cfg(not(pidroid_siwc))]`.
- **`update_check` (G17).** It runs only inside `scripts/emulator-release.sh --update`. Besides the conversation it
  reads back a sealed secret that still opens and one grant; this is the one test where the Keystore-wrapped data key
  crosses an update.
- **Carry k (G4).** `scripts/test.sh` runs `rustfmt --check` directly on the `frb_hidden!` files. Carry l (the pin check
  before the APPROVE launch) can wait, ruled by name in the Task 6 records.
- **Checklist (G15, G20, G21).** `docs/release/checklist.md` gains: run `scripts/anytype-client.sh --if-missing` before
  the build, and `app.pidroid.dev` must be uninstalled (a different package); no throwaway-signed `app.pidroid` ever goes
  on a phone (throwaway keys are for the emulator rehearsal only; until the real key exists the owner tests the debug
  build); a **tag-day block** (change `CLAUDE.md`'s data policy, re-capture the fixture, pin the format versions,
  replace every "delete the data directory" text); and a release-blocking line that the AndroidX, kotlinx and other
  Apache-2.0 notices are in the distribution. Run `scripts/release-check.sh` on the published file.
- Step 1's `ClassDStaticTest` also asserts each exported activity's `taskAffinity` and `launchMode` as found (G20 3).
- A mid-task dated upstream check applies to AGP 9 signing, `apksigner`/`keytool` defaults and the latest `runcloud` (G13).

**Files:** Modify `APP/build.gradle.kts`, `APP/src/{debug,release}/java/app/pidroid/DebugHooks.kt`,
`APP/src/main/java/app/pidroid/HostChannel.kt` (`openSignIn`), `CORE/src/app.rs`, `ui/android/README.md`, `CORE/build.rs`, `CORE/src/providers/{oauth.rs,builtin_table.rs}`,
`runtime-js/scripts/gen-builtins.mjs`, `CORE/src/jni/debug.rs` (`mockSeedConversation`),
`APP/src/debug/java/app/pidroid/debug/SelfTest.kt` (suite `update_check`, outside `all`),
`CORE/tests/providers_table.rs`, `scripts/test.sh`, `.gitignore`. Create `scripts/emulator-release.sh`, `scripts/release-check.sh`,
`docs/release/checklist.md` and the Kotlin JVM test `APP/src/test/java/app/pidroid/ClassDStaticTest.kt`.

**Interfaces:**
- **Produces (Gradle):**
  - `release` loses `applicationIdSuffix` and gets `appLabel` `PiDroid`;
  - `signingConfigs.create("release")` reads `PIDROID_KEYSTORE`, `PIDROID_KEYSTORE_PASSWORD`, `PIDROID_KEY_ALIAS` and `PIDROID_KEY_PASSWORD` from the environment, else from an uncommitted `ui/android/keystore.properties`; with neither, `release` is **unsigned** (no fallback to the debug key);
  - `enableV1Signing = false`, `enableV2Signing = true`, `enableV3Signing = true`;
  - `versionName = "2.0.0"` and `versionCode = (findProperty("pidroid.versionCode") as String?)?.toInt() ?: 20000`;
  - the release ABI default is `arm64-v8a`, and `-Ppidroid.abis` still overrides it (Decision 32).
- **Produces (Kotlin):** `DebugHooks.signInTestHosts: Boolean` (debug `true`, release `false`) replaces the `FLAG_DEBUGGABLE` check in `openSignIn` (`FT#15`).
- **Produces (Rust, Decision 17, F17):** the ChatGPT method is compiled out, not a runtime bool. `CORE/build.rs` emits
  `cargo:rustc-cfg=pidroid_siwc` when `PIDROID_OPENAI_SIWC_CLIENT_ID` is set and non-empty (empty counts as unset), and
  `cargo:rerun-if-env-changed=PIDROID_OPENAI_SIWC_CLIENT_ID`. `gen-builtins.mjs` writes the `CHATGPT` entry of
  `builtin_table.rs`, and `oauth.rs` defines the const, only under `#[cfg(any(feature = "test-hooks", pidroid_siwc))]`.
- **Produces (`scripts/test.sh`, after `:app:assembleRelease`):** it reads the one APK name this run's signing state
  produces (`app-release.apk` signed, `app-release-unsigned.apk` unsigned) and fails if the other also exists, so a
  stale APK is never the one checked (F18). `aapt2 dump xmltree --file AndroidManifest.xml` on it fails if:
  - `android:debuggable` is true;
  - any `pidroid-debug` scheme is present;
  - `SelfTestActivity` or `TestDocumentsProvider` is present;
  - the package is not `app.pidroid`;
  - an exported component is not exactly `.MainActivity` or `.signin.SignInReturnActivity`;
  - `libpidroid_core.so` contains `pidroid-test-client`;
  - `libpidroid_core.so` contains `Sign in with ChatGPT` or `dynamic_agent_client` while `PIDROID_OPENAI_SIWC_CLIENT_ID`
    was unset (the check greps the `.so`, not the manifest).

  When `PIDROID_RELEASE_CERT_SHA256` is set, `apksigner verify --print-certs` must show it. A signed release APK whose
  certificate is an Android debug certificate or v1's public keystore fails.
- **Produces (`scripts/emulator-release.sh [--update]`):**
  1. make a throwaway key with `keytool -genkeypair -keyalg RSA -keysize 4096` in `$TMPDIR` (a `mktemp -d` the trap removes);
  2. build `-Ppidroid.abis=x86_64 :app:assembleRelease` with the `PIDROID_KEY*` variables pointing at it;
  3. push it with `runcloud asset push`, create the emulator with it installed, launch `app.pidroid`, and wait for the accessibility node `Home` (the drive's `expect`);
  4. with `--update`, the debug pair first, since its read-back is the only evidence that the chosen path keeps the app
     and its data: build n with test hooks, run the debug op `mockSeedConversation {title: "update-check"}`, update as
     in step 5, and run `selftest/update_check`. That self-test asserts that the conversation `update-check` reads back
     and that no refusal text shows;
  5. the release pair: build `versionCode` 20001 with the same key. `runcloud` has no install command, so: `android
     delete --save-state --wait`, then `android create --restore-state <id> --install-asset <n+1>`, launch, and expect
     `Home`. If the restore keeps nothing or the install fails, the script stops and prints the session and asset ids;
     the controller does the over-install with the MCP `install_app` tool (`CLAUDE.md` allows it for install) and runs
     `--verify <session>`. Record which path worked in the rulings file (F1);
  6. last, the control (a failed install ends the session): install a same-id APK signed with a second throwaway key and
     expect a refusal. That proves n+1 went over n, not onto a fresh install.

  Every failure exits non-zero, and the key is deleted on exit.

- [ ] **Step 1: Write the failing tests.**
  - `providers_table.rs`: `chatgpt_listed_under_hooks`: under `test-hooks` the OpenAI row lists `CHATGPT`
    (`table_matches_fixture` runs with hooks and is unaffected). A no-hooks unit test in `oauth.rs`,
    `chatgpt_absent_without_client_id`, asserts the row does not list it.
  - Kotlin JVM: `SignInUrlTest` gains `release_hooks_refuse_test_hosts`. `ClassDStaticTest` (F30): `file_paths.xml` is
    exactly the four roots, the `FileProvider` is not exported, and every `PendingIntent` is immutable.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --lib oauth && cargo nextest run -p pidroid-core --features test-hooks --test providers_table`; `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest`. Expected: FAIL.
- [ ] **Step 3: Implement** Gradle, Kotlin, Rust, `test.sh`, `.gitignore`, `emulator-release.sh` and the debug op and self-test. Write `docs/release/checklist.md`:
  - the build on the owner's machine;
  - the throwaway-key rehearsal (`scripts/emulator-release.sh --update`);
  - bumping `webpki-roots` and the bundled packages, and re-running Durable's conformance;
  - capturing the data-dir fixture at the tag (Task 5);
  - recording the SIWC acceptance with the terms link and date (Decision 17);
  - publishing the certificate's SHA-256;
  - archiving the unstripped `.so` files privately;
  - the vulnerability response (who rebuilds and the target time; the private channel slot is an owner item);
  - the release notes Obtainium shows;
  - Pixel items 38, 39, 39a and 40 are required before the tag (F30).
- [ ] **Step 4: Verify.** The Step 2 commands: PASS. `scripts/test.sh` Android part (a full `scripts/test.sh` is allowed
      here, since the manifest checks live in it): PASS. `scripts/emulator-release.sh --update`: PASS. Add **item 39**
      to `ui/android/README.md` (class D on the Pixel, Decision 20): with `adb shell am start` against every component,
      only the two exported ones start; `adb shell toybox nc -l -p 1455` before a ChatGPT sign-in makes it fail closed
      with the port Copy; and a crafted `pidroid://sign-in-done?code=x` does nothing. Add **item 40**: install the
      owner-signed release APK on the Pixel and smoke-test Home, one turn and one card. If both install-over paths fail,
      item 40 also runs the update test, and it is release-blocking (F1).
- [ ] **Step 5: Commit** by path: `build(android): release as app.pidroid, key-ready signing, manifest checks, release and update runs`.

---

### Task 2: The spend cap (W7), class H, and the About page

**Preflight:** F2, F19, F20, F23, G3, G10, G11, G12, G18, G21 (see Preflight rulings)

**From the Anytype phase (Phase 4b Task 2, old P4 Task 14; carry d2):** the third-party notices include `api-bridge-client` (`io.anytype.apibridge:api-bridge-client`, the Android client of the owner's Anytype fork) under the **Any Source Available License 1.0**, its text read from `~/.cache/pidroid-anytype/api-bridge-client-LICENSE.md` (copied there by `scripts/anytype-client.sh`). It is an Android (Gradle) dependency, so `scripts/gen-notices.mjs` adds it beside the Rust and npm sets, and `--check` fails if that file is missing (run `scripts/anytype-client.sh --if-missing --skip-tests` first). The owner accepted the license (Anytype design A1a, 2026-12-08).

**Carry from Phase 4 (e)** (carry b moved to Task 4, G7): (e) Append to `docs/release/known-limits.md`; it already exists, do not create it.

**Files:** Modify `CORE/src/gateway.rs` L36–44, `CORE/tests/gateway.rs`,
`ui/lib/settings/{budget_page.dart,providers_page.dart,settings_page.dart}`, `ui/lib/main.dart`, `ui/pubspec.yaml`,
`scripts/test.sh` (`gen-notices --check`) and the Pigeon set for `appVersion()` (`ui/pigeons/host.dart`, the generated
files, `HostChannel.kt`, `ui/lib/host.dart`, `ui/test/fake_host.dart`; regenerate after Phase 4 Task 8's change). Add to
`docs/release/known-limits.md`, which Phase 4 Task 12 created (it already exists: append to it). Create `CORE/tests/adversarial_spend.rs`,
`ui/lib/settings/about_page.dart`, `scripts/gen-notices.mjs`, `ui/assets/notices/third_party.txt` (generated) and
`ui/test/{about_page_test,budget_page_test}.dart`.

**Added by the preflight rulings (G3, G10, G11, G12, G18, G21):**
- **Known-limits (G10).** Append only what is missing: the money line (under "Spending", with the saved-limit numbers) and the sign-in-identities line. The other lines in the Step 3 list already exist. The F32 line moves to Task 5.
- **About page (G3).** "Known limits" shows the bundled `known-limits.md` in the app (a Flutter asset copied from `docs/release/known-limits.md`, a `--check` that the copy is current, rendered with `safe_markdown` so links stay inert). It must not call `Gateway.openLink`: add one test or grep that no Settings page does. No web link until the owner says the repo is public.
- **Budget line (G11, G18).** `App::budget_line()` rides as a field of `UiBudget` (`CORE/src/ui/api/{mod.rs,types.rs}`, regenerated frb outputs, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, the test fakes); the providers page and the snackbar read it. The line ends "Change it in Settings → Budgets."
- **Notices (G21).** `gen-notices --check` runs in `scripts/test.sh`'s Android section after `anytype-client.sh`; the non-Android path prints SKIPPED.
- **Remote pass (G12).** `adversarial_spend` joins the `PIDROID_TEST_RUNTIME=remote` list in `scripts/test.sh`.
- **Carry b leaves this task** (it moves to Task 4, G7).

**Interfaces:**
- **Produces:**
  - `BudgetLimits::default()` = 300 requests and `100 << 20` bytes.
  - `App::budget_line() -> String` returns the Copy line with the saved limits (the Budget field stores whole MiB, and
    the line divides bytes by 1,048,576 and labels the result `MB`: `100 << 20` shows as `100 MB`, never rounded).
  - `AboutPage(host, gateway)` shows `versionName` and `versionCode` from a new Pigeon `appVersion()` (or `package_info` if already a dependency: check `pubspec.yaml`, and add no new package), a `Known limits` row that shows the bundled copy of `docs/release/known-limits.md` in the app (G3), and `Third-party notices` (`showLicensePage`).
  - `scripts/gen-notices.mjs` writes every license file of:
    - `cargo metadata`'s resolved non-dev packages of `pidroid-core`, `pidroid-runtime`, `pidroid-convert` and `pidroid-codemode`;
    - `runtime-js`'s bundled production packages (`npm ls --omit=dev --all --json`).

    It writes them into `third_party.txt`, with `--check` for `scripts/test.sh`. `main.dart` adds them to `LicenseRegistry`, one entry per package.

- [ ] **Step 1: Write the failing tests.**
  - `gateway.rs`: `default_limits_300_100mib`.
  - `adversarial_spend.rs` (class H; the cap has to hold on every provider route, so the constant and this test land
    together, `FR` §1; the property is that no JS path reaches a provider past the cap, F2): with a cap of 3 requests,
    the 4th is refused on:
    - `fetch` and a codemode `fetch` that name a provider;
    - a `models.*` request;
    - `web_fetch`: an untagged hop on a built-in route is refused as unnamed, and the metered case is a custom
      provider's origin off its prefix under a `net:` grant;
    - a redirect hop from a granted origin onto a provider origin (counted or refused, never free).

    Not metered or refused:
    - an extension test job (none reaches egress: asserted);
    - MCP: a server added on a provider's origin and a provider added on a server's origin are each refused at config;
      an ordinary `tools/call` is not metered (the doc comment and Known limits say so).

    Each refused case asserts that the sink logged nothing, not only the error.

    Also:
    - `async_runaway_ends` (a JS `setInterval` storm ends by watchdog or restart, and the UI's `watch` stream keeps answering);
    - `notification_rate_capped`;
    - `storage_quota_holds`.
  - `ui/test/about_page_test.dart`, `ui/test/budget_page_test.dart` (the line), `ui/test/providers_page_test.dart` (the line under the key field; the snackbar after the first save).
- [ ] **Step 2: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test gateway --test adversarial_spend`; `flutter test test/about_page_test.dart test/budget_page_test.dart test/providers_page_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement.** Write `known-limits.md` from `DESIGN` W12 and these rulings:
  - grants apply to the whole runtime;
  - standing grants are exfiltration channels;
  - a lost unlocked phone;
  - power loss can repeat a side effect;
  - sign-in identities;
  - PiDroid asks for secrets only in Settings;
  - cut diff lines cannot be read in the app;
  - the OpenRouter key outlives sign-out and a cancelled exchange;
  - `shortService` against the 5-minute sign-in timeout;
  - the spend cap is not a limit in money, and covers AI providers only: MCP and `net:` traffic is uncapped (F2);
  - a tagged request can reach a keyless custom provider's route, and the user's own provider account, with no card
    (F3);
  - the MCP pin fixes what the server sent, not what the user read (F4);
  - Part B's status (filled in by Phase 4 Task 12 or Task 6).

  Add `node scripts/gen-notices.mjs --check` to `scripts/test.sh`. Grep `app_test.dart` for the Settings list, and update any journey that counts its rows.
- [ ] **Step 4: Run** the same tests: PASS. A finding without a fix becomes a §9 row in the rulings file, and its test is marked `#[ignore = "finding P4-H<n>: …"]`.
- [ ] **Step 5: Commit** by path: `feat: 300 requests and 100 MiB a day by default, cap on every provider route, About
      page with notices`.

---

### Task 3: Class C (secrets, OAuth included), W13, and class D's listener tests

**Preflight:** F24, G2, G4 (i, j), G12 (see Preflight rulings)

**Added by the preflight rulings (G2, G4 i and j, G12):**
- **W13 is already built (G2).** Keep `session.rs` unless a new test fails. Add `cancel_after_store_is_done` only if no existing test pins it; do not add `cancel_during_exchange_wins` (`cancel_during_exchange_stores_nothing` in `signin_app.rs` covers it), so Step 2's "FAIL on the cancel test" cannot happen. Add the OpenRouter and Anytype keys to the existing heap-scan needles (no second scan); extend `listener_flood_bounded_and_closed` and `head_over_8k_431` for state-guessing and for 431/400 counting toward the cap, and extend `busy_fixed_port` to 1455. Record "W13 done in 2h (I1, ruling 11)" in the rulings file.
- **Carries i and j (G4).** Zeroize the secret clones on the egress hops (`CORE/src/egress/mod.rs` `filtered`) and the sealed value on replace (the secret store); timeboxed to about half a day, else a §9 row with a pre-tag ruling. Files add those two.
- **Remote pass (G12).** `adversarial_oauth` joins the `PIDROID_TEST_RUNTIME=remote` list in `scripts/test.sh`.

**Files:** Modify `CORE/src/signin/session.rs`, `CORE/tests/{signin_app.rs,adversarial_secrets.rs,signin_listener.rs}`. Create `CORE/tests/adversarial_oauth.rs`.

**Interfaces:**
- **Produces:** in `SignInSession`, a cancel sets a `cancelled` flag checked under the store's write lock immediately before `put_credential`. If set, the exchange's result is dropped (zeroized) and the state is `Cancelled`. A cancel after the commit leaves `Done`, and `message` stays `Signed in to <provider>.` (Decision 31).

- [ ] **Step 1: Write the failing tests.**
  - `signin_app.rs`: `cancel_after_store_is_done`, only if no existing test pins it (the cancel-during-exchange tests already exist, G2).
  - `adversarial_oauth.rs`:
    - `tokens_never_in_runtime_heap`: add access tokens, refresh tokens and OpenRouter keys to the shared heap-scan
      helper in `tests/common` (Phase 4 Task 12 scans the child for keys with it; no second scan, F24);
    - `tokens_not_in_logs_audit_diag_errors_exports`: one marker token, searched in logs, `Diagnostics`, every audit row, every `UiNotice`, every error text, an export archive (decrypted in the test) and the Markdown export;
    - `placeholder_in_url_or_other_header_refused`;
    - `placeholder_to_wrong_origin_refused`;
    - `refresh_racing_revoke` (a sign-out during the refresh leaves nothing stored);
    - `refused_request_never_refreshes` (2h ruling 9).
  - `signin_listener.rs` (class D, Decision 20):
    - `state_guessing_bounded` (32 wrong `state`s end the sign-in, with the Copy);
    - `hyper_431_and_400_count_toward_cap` (if the cap does not count them, fix it here: the 2h ledger minor);
    - `port_squatted_fails_closed` (a socket on 1455 before start gives the port Copy and stores nothing).
- [ ] **Step 2: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test signin_app --test adversarial_oauth --test signin_listener --test adversarial_secrets`. Expected: FAIL on any new test or finding (W13 itself is already built).
- [ ] **Step 3: Implement** the cancel rule and any fix the tests force. A heap-scan copy of a token found in a serde buffer decides the deferred "zeroize serde feature" minor (2g T3): fix it here.
- [ ] **Step 4: Run** the same command: PASS.
- [ ] **Step 5: Commit** by path: `fix(signin): a cancel during the exchange wins; class C and D listener tests`.

---

### Task 4: Classes E and F, boundary robustness and egress

**Preflight:** F21, F25, G1, G6, G7, G12, G23 (see Preflight rulings)

**Carry from Phase 4 (a, b):** (b) make the host-call caps (256 calls / 128 MiB of arguments) backpressure or a higher call cap before the release tag, with a test that an honest turn of several max-size host calls is not killed; (a) see below.

**Added by the preflight rulings (G1, G6, G7, G12, G23):** Task 4 takes carries a and b, as a **second commit with its own review**, so the class E and F tests are not held up.
- **Carry a moves here from Task 6 (G1).** A Stop that has not ended the turn within about 10 s discards the runtime child. Add a Rust-visible stop entry if none exists. Files add `CORE/src/runtime_child/remote.rs`, `CORE/src/agent.rs`, the Stop path and `docs/release/known-limits.md` (rewrite its Part B / Stop lines). Test `stop_discards_heartbeating_child`: a hostile child that heartbeats and ignores the abort is discarded within about 10 s, the turn ends, and the next call gets a fresh child. If the Stop path is deeper than about a day, carry a stays the Known limit already written, ruled by name (Force stop and the daily cap bound it).
- **Carry b moves here from Task 2 (G7).** Backpressure (the core stops reading the child's pipe), not a bigger `MAX_HOST_BYTES`; only the call-count cap may rise. Tests `honest_max_size_host_calls_not_killed` and a hostile flood whose bound still holds.
- **Remote pass (G12).** `adversarial_boundary` and `adversarial_egress` join the remote list in `scripts/test.sh`; only the pure frame proptests may stay in-process, stated in a comment.
- **G23.** `local_network_resolver_only_for_its_host` pins the rule for other hosts. A separate test documents the Anytype-socket residual (asserts no key is sent); it is not a red finding.

**Files:** Create `CORE/tests/adversarial_boundary.rs` and `CORE/tests/adversarial_egress.rs`. Carries a and b modify `CORE/src/runtime_child/remote.rs`, `CORE/src/agent.rs` and `docs/release/known-limits.md`. Fixes go where tests find them.

**Interfaces:**
- **Consumes:** `boundary.rs` and `host_args.rs` (still `CORE/src/host_args.rs`) and `pidroid_runtime::boundary` decoders, Phase 4 Task 9's `exfil_rig`, and the convert, codemode and runtime wires.

- [ ] **Step 1: Write the class E tests.**
  - `decoders_never_panic` (proptest): hostile `Message`s (deep JSON, huge strings, invalid UTF-16 surrogates in JSON escapes, too many buffers, oversized buffers) fed to every registered host function. Enumerate them from the agent's `HostTable` names, so a new host function is covered automatically (Decision 29). **Assert:** no panic, and a refusal.
  - `capability_without_grant_per_kind`: one call per capability kind (`fs`, `net`, `secret`, `surface`, `device`,
    `model`, `mcp`) from a tool, a hook, a background task and a codemode script (`SPEC` §10, "capability calls with no grant"). It asserts `SPEC` §7.3's
    default per kind: ask kinds file a card, deny kinds are refused with an audit row, and allow kinds succeed only
    within their rule. The allow set is a table in the test, checked against `default_mode` over an enumerated list, so
    a default that later becomes Allow fails it. Each allow kind has its negative from all four callers: a secret toward
    an unbound origin, an unconfigured model, a read outside the mounts, an MCP tool that is read-only but not pinned.
    None mints a grant row (F21).
  - `convert_and_codemode_frames_hostile`: proptest frames on the converter's and codemode's wires. Each ends in a
    refusal or a kill;
  - `hostile_runtime_frames_proptest` (moved from Phase 4 Task 12, unconditional, F25): arbitrary `RuntimeChild` frames never
    panic the core and always end in a refusal or a kill;
  - `sandbox_frame_orders_hostile` (F25): hostile `SandboxChild` frame orders against `ProcessSandbox` (Phase 4 Task 5's
    proptest covers decoding only).
- [ ] **Step 2: Write the class F tests.**
  - `ssrf_forms_blocked`: `http://2130706433/`, `http://0177.0.0.1/`, `http://[::ffff:127.0.0.1]/`, `http://0.0.0.0/` and `http://[::]/`;
  - `dns_rebinding_against_pin` (the resolver answers public, then loopback: the pin holds);
  - `localhost_exception_cannot_reach_1455` while a sign-in runs;
  - `local_network_resolver_only_for_its_host`;
  - `https_to_http_downgrade_carded_per_hop` (pulled-up minor).
- [ ] **Step 3: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test adversarial_boundary --test adversarial_egress`. Fix each finding with its own unit test, or record it as a §9 row and `#[ignore]` the test, as in Phase 4 Task 9.
- [ ] **Step 4: Run** them again, plus the suites a fix touched. Expected: PASS (or ignored and recorded).
- [ ] **Step 5: Commit** by path: `test(adversarial): classes E and F`.

---

### Task 5: The backup before an upgrade (W10) and class G

**Preflight:** F15, F32, G8, G10, G12, G19, G20, G22, R3, R4 (see Preflight rulings)

**Carry from Phase 4 (c):** the runtime child's `Start` answer carries its Durable version and bundle digest, checked for equality against the core's own constants (G8, below).

**Added by the preflight rulings (G8, G10, G12, G19, G20, G22, R3, R4):**
- **Carry c, as ruled (G8).** The core uses its own `bundle::DURABLE_VERSION` and runs `backup_before_upgrade` **before it spawns the child**; the child's string never chooses the backup. The `Start` reply carries `{durable, bundle_sha256}` as an equality check only: a mismatch refuses to start with a clear error (no kill-and-retry), and both strings are length-capped. `RTC/build.rs` emits the bundle SHA-256 constant in every build (supersedes F15's "drop `RTC/build.rs`" for that constant only; drop the digest and keep the version if this grows). Files add `RTC/src/wire.rs`, `RTC/src/child.rs`, `CORE/src/runtime_child/remote.rs` and `RTC/build.rs`. Extend Task 4's `hostile_runtime_frames_proptest` to the new reply fields.
- **Restore action (R3).** A minimal trusted "Restore the copy from before the update" action in Settings, shown only when a pre-update copy exists, so the backup is reachable. Files add the Settings page, the Rust UI API for it and its test (`restore_preupdate_copy_only_when_present`).
- **Stamp tests (R4).** `newer_than_bundled_stamp_refuses` (a restored newer export refuses, no backup, no open); `backup_synced_and_renamed_before_stamp` (a crash after the copy leaves no half backup that the next start trusts). One generation is kept, ruled: a second upgrade overwrites the previous copy (Known limits line).
- **Format inventory (G19).** One table of every stored format and its version constant (`policy.db`, the secrets file, `KEY_FILE_FORMAT`, `skills.json`, `providers.json`, `mcp.json`, `surfaces.db`, `opened-by.json`, the export archive) and one test `format_versions_pinned` that pins them to the release fixture. No format bump is planned in Phase 4b; a new file or audit kind is not a bump. `datadir.rs`'s layout doc lists the new paths.
- **Fixture (G22).** Captured **after** Step 3 writes the stamp, so it is what a 2.0.0 install leaves, in `CORE/tests/fixtures/datadir-2.0.0/` (named by version; later releases add fixtures and never overwrite it). It holds every frozen format: a custom provider, a sealed secret, a sign-in credential, a surface, saved budget limits, an Anytype server entry, and a committed export archive made by this version with a test (`export_archive_2_0_0_restores`) that a later build restores it. Keep `missing_stamp_with_db_backs_up` for F32. Add the script name to Task 1's checklist line.
- **Copy (G20).** Replace the "delete the data directory" text at about ten sites (`skills.rs`, `providers/custom.rs`, `policy/schema.rs`, `secrets/{file,mod,cipher}.rs`, `surfaces.rs`, `mcp/config.rs`) with a "Clear storage" instruction. The refusals themselves stay until the owner sets the release date.
- **Known limits (G10).** Task 5 writes the F32 line ("a restored older export migrates with no backup") and the one-generation line.
- **Remote pass (G12).** `adversarial_persist` joins the remote list in `scripts/test.sh`.

**Files:** Create `CORE/src/backup.rs`, `CORE/tests/backup.rs`, `CORE/tests/adversarial_persist.rs`,
`CORE/tests/fixtures/datadir-2.0.0/` and `scripts/capture-datadir-fixture.sh`. Modify `CORE/src/policy/audit.rs`
(`BackupMade`), `CORE/src/datadir.rs` (layout doc, `backups_dir()`), `CORE/src/agent.rs` (call before the runtime opens
storage) and `CORE/src/export.rs` (`backups/` is never exported, and a restore empties it).

**Interfaces:**
- **Consumes:** `pidroid_runtime::bundle::DURABLE_VERSION` (Phase 4 Task 3).
- **Produces:**
  - `pub struct OpenedBy { pub durable: String }` stored in `db/opened-by.json` (written atomically).
  - `pub fn backup_before_upgrade(dir: &DataDir, bundled: &str, free_bytes: impl Fn(&Path) -> io::Result<u64>) -> Result<BackupOutcome, BackupError>`, which:
    - does nothing when the stamp equals the bundled version, or when there is no `harness.db` (a fresh dir: it writes
      the stamp);
    - backs up first when the stamp is missing or unreadable next to an existing `harness.db` (F32: after release that
      state is real, and it would migrate silently);
    - skips the backup for a restored older export, whose archive is the user's copy (stated in its doc comment);
    - otherwise checks free space ≥ the size of `harness.db` plus its WAL, plus 10 %;
    - copies with rusqlite's online backup API to `backups/pre-durable-<bundled>/harness.db`, replacing any older generation;
    - audits `BackupMade { from, to, bytes }`;
    - then writes the new stamp.

    `BackupError::NoSpace { needed_mb }` gives the Copy refusal, and the agent does not start.
  - `scripts/capture-datadir-fixture.sh`: runs the `#[ignore]`d test-hooks test `capture_release_fixture` (in
    `backup.rs`, with `--run-ignored`), which drives `App` with `test-support`'s mock provider and MCP server through
    one conversation with a tool call, one grant, one MCP server, one skill and one installed extension (the CLI has no
    commands for these, F15). The script then copies the data dir, with `keys/` replaced by a test key wrapper the
    fixture test can open, into `CORE/tests/fixtures/datadir-2.0.0/`.

- [ ] **Step 1: Write the failing tests.**
  - `backup.rs`:
    - `fresh_dir_stamps_no_backup`;
    - `missing_stamp_with_db_backs_up` (F32);
    - `same_version_no_backup`;
    - `version_change_backs_up_then_stamps` (the copy opens, its rows equal the source's, and the audit row exists);
    - `one_generation_kept`;
    - `backup_enospc_refuses_upgrade` (Review Focus 5: `free_bytes` returns too little; the Copy text with the right MB; no stamp change; the original is untouched);
    - `backups_not_exported`;
    - `fixture_holds_no_key_but_test_wrapper`: its failure text says to re-capture at every format bump before the tag;
    - `release_fixture_opens`: the fixture dir opens, the agent starts, and the conversation, grant, server, skill and extension are listed.
  - `adversarial_persist.rs` (class G):
    - `runtime_cannot_change_core_state`: through raw host calls, the runtime tries to write grants, pins, skills, instructions, secrets and `/extensions`, and to enable an extension. All are refused, and the SHA-256 of `policy.db`, `config/*` and `keys/*` is unchanged;
    - `crafted_archive_refused_or_inert`: a `tests_stamp` of the wrong type (pulled-up minor, 2b L70), an extra grant row and a path-traversal member are each refused or restored without new grants;
    - `restore_after_self_corrupted_durable` (`FT#18`): the runtime writes garbage into its own tables through `sql_*`, and the user restores the last export: the conversations are back.
- [ ] **Step 2: Run them.** `bash scripts/capture-datadir-fixture.sh`, then `cargo nextest run -p pidroid-core --features test-hooks --test backup --test adversarial_persist`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces and the export exclusion.
- [ ] **Step 4: Run** the same command, plus `--test export --test storage_facade`. Expected: PASS.
- [ ] **Step 5: Commit** by path, the fixture included: `feat(core): back up harness.db before a Durable upgrade; class G`.

---

### Task 6: Phase end

**Preflight:** F1, F14, F26, F27, F30, F31, G1, G4 (m), G5, G6, G16, G20, G21, R5 (see Preflight rulings)

**Carries from Phase 4 (f, g, h):** see "Carries from Phase 4" above (carry a moved to Task 4, G1): (f) re-check `@a2ui/*` for a zod 4 release and record the Phase 4 Task 2 advisory findings in the rulings file; (g) the phase-end runs include the remote-runtime pass now in `scripts/test.sh`, emulator `all`, `ui`, `splitprobe` and `splitlifecycle`, and the Anytype journeys once that phase lands; (h) triage the deferred Phase 4 minors list.

**Added by the preflight rulings (G1, G4 m, G5, G6, G16, G20, G21, R5):**
- **No product change (G1).** Carry a moved to Task 4. A failure found here gets its own commit and a scoped re-review. Carry h fixes are taken by the task already touching the file (Task 1: the `debug.rs` doc comment; Task 4: the runtime-child minors); the rest is triaged and ruled by name. Carry l and carry m (display only) default to "can wait".
- **Release artifact (R5).** Step 2 also re-runs `scripts/release-check.sh` and the positive-control greps on the final commit's release build, and the whole-branch review names the release build type (the `DebugHooks` release variant, the `pidroid_siwc` cfg, `test-hooks` off) as a focus.
- **Records (G20, G21).** Under "Departures from `DESIGN`": W10 narrowed to Durable's `harness.db` (D18), the "delete the data directory" refusals kept until the owner sets the release date, and signing with a throwaway key in a cloud session. Record the AndroidX and kotlinx notices as release-blocking before the tag.
- **Files (G16).** Add `ui/integration_test/app_test.dart` (Step 1 needs it).

**Files:** Modify `scripts/emulator-selftest.sh` (W16) and `ui/integration_test/app_test.dart`, and create `docs/perf/2026-12-xx-phase4-cards.md`. Modify `docs/testing/user-journeys.md`, `docs/release/known-limits.md`, `SPEC`, this plan (Entry record) and the rulings file `PLANS/2026-12-07-pidroid-v2-phase4-release-readiness-rulings.md`.

- [x] **Step 1: W16, card counts.** The `ui` run's driver counts the `PidroidTest CARD shown <kind>` and `CARD answered
      <kind>` lines per journey, which the integration test's card helpers (`cardWith`, `answerCard`, `allowOnce`,
      `answerWithoutCard`) print through the `PidroidTest` printer (F26), and writes a per-journey table to
      `docs/perf/2026-12-xx-phase4-cards.md`. The file says the table counts cards the journey answered. Check it with
      `bash -n scripts/emulator-selftest.sh` and a dry parse of a saved log.
- [x] **Step 2: Full runs** (PATH exported, `PIDROID_REQUIRE_AUDIT=1`): `scripts/test.sh` PASS, with Flutter and Android
      steps run and the audits checked. `scripts/emulator-selftest.sh ui` PASS, with every journey and drive OK (38 of
      38). `scripts/emulator-selftest.sh all` PASS (48: it gains `runtime_child_isolated`), plus any test Tasks 1–5 added to those suites (G5). `splitprobe`,
      `splitlifecycle` are outside `all`, so name each and run it: PASS. `update_check` runs only inside `scripts/emulator-release.sh --update` (G17). `scripts/emulator-release.sh
      --update` PASS, on either install path (F1). Print the count of `#[ignore]`d adversarial tests with each finding's
      §9 row (F30). Fix every failure with its own commit before going on.
- [x] **Step 3: Records.**
  - The "Last runs" paragraph of `user-journeys.md`: counts, durations, commit, `bootMs`.
  - The Entry record below.
  - The rulings file:
    - Decisions 1–33 with any change;
    - "Departures from `DESIGN`", one by one (F30), and each preflight ruling's outcome;
    - every finding and §9 row from Phase 4 Task 9 and Tasks 2–5;
    - Fable's advice at each review and the ruling taken;
    - the Part B decision and its numbers;
    - the owner items and "also waiting" list;
    - deferred minors per `DESIGN`'s triage table.
  - Known limits: Part B's final status.
- [x] **Step 4: Architecture spec updates** (`DESIGN` "Architecture spec updates", amended). Cite rows by section and
      row text, never by line number (F27, G6):
  - §7.1 (the Phase 4 split bullet and the measured-cost bullet) and §8 "Chosen: a message-only interface from v1, with the split in Phase 4" (the measured cost and decision, "provisional until the Pixel run"; "measured in Phase 1" corrected);
  - §7.3 (the memory-safety bullet) and the §9 row "A memory-safety bug in the engine exposes the Rust core before the split" (per the decision);
  - §7.3's `mcp:<server>/<tool>` row and the §9 row "Approval fatigue" (MCP asks by default; opt-in auto-allow pinned to tools and instructions);
  - §7.8 (skill directories and the replay-semantics table; extension tests in an isolated process);
  - §9 (the re-assessment column, rows N1–N13, and this phase's findings);
  - §10 (the eight classes, the Phase 11 property rule and the Phases 5–10 rule, Decision 29);
  - §11 (Phase 4's entry);
  - §12 "Schema-versioned backups (OD-17)" (OD-17's backup done);
  - §14 "The default request and byte cap values" (300 requests, 100 MiB).

  The §9 rows "A long background local generation delays foreground work (Phase 3)" and "An inference crash or memory
  kill takes down the Rust core" stay with Phase 3. The "Cloud spend runs away" row is this phase's to update, and the
  Anytype "Port squatting after an Anytype logout" row is already current.
- [x] **Step 5: Commit** by path: `test: phase 4 full run; architecture spec follows plan 4`.

---

## Entry record

- Phase end (Task 6), 2026-12-08 at 5b4044a: `PIDROID_REQUIRE_AUDIT=1 scripts/test.sh` PASS (36m26s; workspace 1871,
  remote pass 128, Flutter 480, runtime-js 307); emulator `ui` 38/38, `all` 48/48, `splitlifecycle` 2/2, `splitprobe`
  1/1, `perf` 6/6; `scripts/emulator-release.sh --update` PASS on the restore-state path. Two test faults fixed
  (e33daa4, 5b4044a); W16 in 3ea146e and `docs/perf/2026-12-08-phase4-cards.md`. One `#[ignore]`d adversarial test
  (P4-H1, §9). Part B: go, provisional until Pixel item 38. `SPEC` updated (§7.1, §7.3, §7.8, §8, §9, §10, §11, §12,
  §14). Records: the rulings file's "Phase 4b end (Task 6)". Open for the owner: the owner items there.

---

## Known gaps after Phase 4b

Carried from the Phase 4 plan's "Known gaps after Phase 4" (rows that Tasks 1–6 touch):

- **Device-level class D and Doze run only on the Pixel** (items 38–39), because run.cloud has no shell (Phase 4 Decisions 3, 20). Items 38, 39, 39a and 40 are required before the tag (F30).
- **The real release key, the license, the Play checks and the vulnerability channel are owner items.** The release cannot ship before items 1, 3 and 4.
- **A keyless custom provider's route, and the user's own provider account, are reachable with no card** (F3).
- **MCP and `net:`-granted traffic is uncapped** (F2). The spend cap covers AI providers only.
- **A restored older export migrates with no backup** (F32).
- **If both install-over paths fail** (F1), the update test moves to Pixel item 40 and is release-blocking.
