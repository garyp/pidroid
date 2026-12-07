# PiDroid v2 Phase 4 (Release Readiness) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PiDroid can be handed to strangers. Agent-drafted code never runs in the core's address space before a card. The cost of moving the whole agent runtime out of process is measured, and the move is decided and, on go, built. The adversarial suite covers eight attack classes. Defaults suit strangers: MCP tools ask, cards cannot be tapped blind, and the spend cap limits spend. The release build has its own package id, a key-ready signing config and manifest checks, and it is run and updated on an emulator.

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

## Decisions (owner may override)

Each line gives the question, the ruling and its cost if wrong. **[F]** follows Fable, **[≠F]** departs from Fable and says why, and **[P]** is the planner's own call where Fable said nothing.

1. **Build order?** The M5 lifecycle probe runs first as a one-day check (Task 1). The W3 fixes (Tasks 4, 6, 8, 9) interleave with W1 (Tasks 3, 5, 7), since they share no files. **[F]** `FR` §1. *Cost:* if M5 fails, Part B's design changes before any transport is built, which is the point.
2. **How the child binds?** `BIND_AUTO_CREATE` alone, never `BIND_NOT_PERCEPTIBLE`, so `:runtime` inherits the caller's importance. **[F]** `FR` §1, verified: `CodemodeClient.kt` L75–77 and `ConvertClient.kt` L277–279 both add `BIND_NOT_PERCEPTIBLE`. *Cost:* under memory pressure Android may kill the main process before the child. That is today's behaviour.
3. **How M5 is measured on run.cloud?** Neither the runcloud CLI nor the MCP tools offer a device shell (`runcloud android --help`, checked 2026-12-07: there is no `shell` and no `adb`). So `dumpsys deviceidle force-idle` and an `adb shell` attacker cannot run there. The emulator check is: `:runtime`'s `/proc/self/oom_score_adj` against the main process's, survival for 11 minutes in the background with the FGS running, and a `simulate-memory-warning`. Forced Doze goes on the Pixel checklist (item 38). **[≠F]** `FR` §5.4 asks for forced Doze; the tool cannot do it, so the Pixel does. *Cost:* the emulator verdict on M5 is weaker, and the Pixel run carries Doze.
4. **Do child deaths with no turn in flight count toward `restartLimit`?** No code change. Durable "counts each task a crash, eviction, or reset cut off … every task running when a process dies" (Pi Durable 1.8.0 README L265), so an idle death already counts nothing. Two tests pin it: idle death gives +0 and a death mid-turn gives +1. **[≠F, partly]** `FR` §5.4's risk is adopted as tests. Its implied fix is unneeded, as upstream shows. *Cost:* an OS kill of a busy child counts as a crash, as a whole-process kill does today.
5. **Does Part A pre-send modules or serve them over frames?** Over frames: `module_resolve`/`module_load` asked by the child and answered from `ExtModules` in the core. **[P]** `ExtModules` and the 2a import map stay in the core, and Part B needs the same frames. *Cost:* one round trip per import in a test job, a few ms.
6. **One frame crate?** `pidroid_runtime::wire` serves Part A and Part B. The converter and codemode keep their own wires. **[P]** Their protocols are shipped and tested, and merging them is churn with no security gain. *Cost:* three framing codecs to fuzz (class E covers all three).
7. **Import churn of the split?** `pidroid-core` re-exports `pidroid_runtime::{runtime, shims, boundary}` under the same paths, and `agent::BUNDLE_*` re-exports `pidroid_runtime::bundle::*`. **[P]** `DESIGN` risk "crate split churns imports". *Cost:* two names for one item until a later clean-up.
8. **Which metrics gate Part B?** The gates are M2 (added streaming latency), M7 (added time to first token, new) and M5. M1 is reported per crossing and for a long-reply turn, and it only sends the work to batching. M3 and M4 are recorded, not gated. A miss of M2 counts only if the median and the p95 both miss, in both runs. **[F]** `FR` §5.1–5.3 and the de-scoping ruling. *Cost:* a slow split that streams smoothly ships. The user sees the cost only as a later first token, which M7 bounds.
9. **Who decides no-go?** An emulator pass means go (provisional until the Pixel). A miss after batching goes to the owner with the numbers. Only an M5 failure on the Pixel is an automatic no-go. While the owner decides, Task 12 takes its "no-go for now" branch and the phase goes on. **[F]** `FR` §5.5, plus **[P]** for not blocking the phase. *Cost:* if the owner later says go, Part B's default switch (Task 12's go branch) runs after Phase 4.
10. **M7 thresholds?** Added time to first token ≤ 50 ms is go, and ≤ 100 ms after batching. **[P]** `FR` asked for the metric but set no number. 50/100 mirrors M1's bands and `SPEC` L251. *Cost:* the numbers are guesses, the owner may change them, and the run records the raw values.
11. **MCP default (Q10)?** A new server asks before every tool. "Allow read-only tools without asking" is opt-in and pins a digest of each read-only tool and of the server's `instructions`. A changed digest drops the server's auto-allow, files a notice and asks again. **[F]** `FR` §3 Q10 adds `instructions`. *Cost:* more cards for servers that change often.
12. **Where the pins live?** In `config/mcp.json`, at version **2**. A version 1 file is refused with the existing "delete the data directory" text. **[P]** `CLAUDE.md` pre-release policy: no migration. *Cost:* testers re-add their servers.
13. **How digests are computed?** SHA-256 over canonical JSON (keys sorted, no whitespace) of `{name, title, description, inputSchema, annotations}`, and over the `instructions` bytes as received. Tool order in the list does not matter. **[P]** *Cost:* a server that only reorders keys keeps its pins. That is intended.
14. **Arming (Q11)?** 600 ms after the card is first fully on screen, and again after a content change the user did not cause. Picking a duration, scrolling, rotation and the keyboard do not re-arm. **[F]** `FR` §3 Q11. *Cost:* a card replaced in under 600 ms needs a second look, which is intended.
15. **Overlay filter (Q11)?** `filterTouchesWhenObscured` and `setHideOverlayWindows(true)` are set only while a trusted card shows, through one Pigeon call that is reference-counted in Dart. **[F]** `FR` §3 Q11. *Cost:* the whole-app overlay protection the design wanted is gone outside cards, which never needed it.
16. **Cut diff (Q8)?** The extension card and the skill card both read "Install without seeing N lines". The button is armed and needs a second tap. Known limits says the cut lines cannot be read in the app. **[F]** `FR` §2 (skill card), and **[≠F]** `FT#11`'s "refuse", which `FR` withdrew. *Cost:* a determined user can still install unseen code, as `SPEC` L336 accepts.
17. **Sign-in identity (Q4, W5)?** One method exists (`oauth.rs` L54, verified). A build without test hooks lists "Sign in with ChatGPT" only when `PIDROID_OPENAI_SIWC_CLIENT_ID` is set at build time. Otherwise the method is absent from the Rust table. Setting it to `dynamic_agent_client` is the owner's explicit acceptance. The release checklist records it with the terms link and the date. There is no identity field and no allow-list until 2j. **[F]** `FR` §2, §3 Q4 and the de-scoping ruling. *Cost:* the owner's own release builds lose ChatGPT unless the variable is set.
18. **Data policy (Q7)?** Back up `harness.db` (SQLite backup API) to `backups/pre-durable-<new>/` before the first open by a different bundled Durable version, keyed on a stamp file, `db/opened-by.json`. A data-dir fixture is captured now and re-captured at the release tag (release checklist). No previous-version fixture. **[F]** `FR` §3 Q7. The stamp trigger is **[P]**: PiDroid's own formats are refused before release, so only Durable upgrades reach the backup, and Rust cannot read Durable's schema version. *Cost:* a Durable bump that changes no schema still makes one backup copy.
19. **Backup on a full disk?** The upgrade does not run. The core refuses to start the agent with: "PiDroid needs <N> MB free to back up your conversations before updating them. Free some space and open PiDroid again." **[P]** *Cost:* the user is blocked until there is space, rather than risk losing conversations.
20. **Hostile-local-app tests (class D)?** The listener attacks run in Rust on desktop (Task 15). The exported-component check is the release-manifest assertion (Task 13). `am start` and `nc` from another UID go on the Pixel checklist (item 39), because run.cloud has no shell (Decision 3). **[≠F, ≠DESIGN]** The design put them on the emulator. *Cost:* the device-level class D runs only when the owner runs the checklist.
21. **Class A shape?** One test per exit, plus a few tests that a source's text enters the prompt only by a route the user chose. No sources-by-exits matrix. **[F]** `FR` §4 and the de-scoping ruling. *Cost:* a source-specific Rust path would be missed. None exists today, because every source reaches JS as text.
22. **Signed-release run?** `scripts/emulator-release.sh` builds the x86_64 release APK, signs it with a throwaway key made with `keytool` in the session's scratch directory (never committed), installs it on run.cloud, launches it and checks that Home renders. **[F]** `FR` §4 missing 3. The throwaway key is **[P]**: the real key is an owner item. *Cost:* the real key's certificate is first exercised on the owner's machine.
23. **Update-over-install?** The same script installs a release with `versionCode` n+1 over n, signed with the same throwaway key, and checks that Home renders. A debug pair (n, n+1) with test hooks makes a conversation before the update and checks that it reads back after. **[F]** `FR` §4 missing 4. The two pairs are **[P]**: a release build has no hooks to make or read data. *Cost:* the data check runs on the debug variant's code path, which shares every format with release.
24. **Supply-chain gate?** `cargo deny check advisories bans sources` and `npm audit --omit=dev --audit-level=high` run once in Task 2 and then in every `scripts/test.sh` run. They warn without network in a task run and fail at phase end. `licenses` waits for the owner's license choice. **[F]** `FR` §1 (run early). Deferring `licenses` is **[P]**: its allow-list depends on the license. *Cost:* an incompatible license is not caught until the owner picks one.
25. **Spend cap (Q6)?** 300 requests and 100 MiB a day. **[F]** `FR` §2 accepted 300. *Cost:* a heavy user hits the cap and raises it in Settings.
26. **First-run disclosure?** The app has no first-run screen (`ui/lib` checked). The line shows under the key field on the Providers page and on the Budget page, and once as a snackbar after the first credential is saved. It does not promise a dollar amount. **[F]** `FR` §2 note. **[P]** for its placement. *Cost:* a user who never opens Providers never sees it, but such a user has no provider configured.
27. **Third-party notices?** A generated `ui/assets/notices/third_party.txt` (Rust crates' and bundled npm packages' license files), added to Flutter's `LicenseRegistry`, shown from Settings → About → "Third-party notices" (`showLicensePage`). There is no PiDroid `LICENSE` until the owner picks one. **[F]** `FR` §1 (notices are P1), using no new dependency. *Cost:* the generator script needs updating when a crate's license-file naming is unusual.
28. **Play-policy review (W11)?** It is entirely owner items. The agent writes no review document. `DESIGN`'s checklist is copied into Owner items. **[F]** `FR` §1. *Cost:* none for Obtainium.
29. **Suite rule for Phases 5–10?** Each phase that adds a host call, a capability or a device provider adds its class A exit and its class E decoder test in that phase. Written into `SPEC` §10 at phase end. **[F]** `FR` §4 missing 2. *Cost:* every later plan carries two more tests.
30. **APK size while both libraries hold the bundle?** Accepted. Until Part B ships, `libpidroid_core.so` and `libpidroid_runtime.so` both embed the bundle bytecode. **[P]** *Cost:* several MB more APK. On go, Task 12 removes the engine from release `libpidroid_core.so`.
31. **Cancel during the exchange (W13, C8)?** A cancel that arrives before the store commits wins: the result is discarded and the session ends `Cancelled`. After the commit, the session ends `Done` and the UI says "Signed in". **[F]** `FT#16`. *Cost:* an OpenRouter key made by the discarded exchange stays on the user's account (Known limits).
32. **Release versions and ABIs?** `versionName` `2.0.0`, and `versionCode` comes from the Gradle property `pidroid.versionCode` (default `20000`). The release build defaults to `arm64-v8a` only, minify stays off, and the debug build keeps both ABIs. **[P]**, following `DESIGN` steps 5–7. *Cost:* none until a release. The tag is the owner's.
33. **Journeys?** Happy paths only, as ruled: no new journey tests an attack. Task 8 updates journeys whose controls change (arming). **[P]** *Cost:* none.

---

## Owner items

Nothing in this plan depends on these. Each has a place where the work stops and waits.

1. **The license.** Pick one; then add `LICENSE`, the PiDroid entry in the About page's notices, and `cargo deny`'s `licenses` check (Decision 24). It also gates OpenAI's open-source SIWC route.
2. **The release date and channel.** Obtainium is the working assumption (OD-9, `DESIGN` Q9). The date decides when to freeze formats (Q7), when to change `CLAUDE.md`'s data policy, and when to re-capture the data-dir fixture at the tag.
3. **A private vulnerability-report channel** (GitHub private reporting or a `SECURITY.md` address). `docs/release/checklist.md` leaves a marked slot for it.
4. **The release signing key.** Create it (RSA 4096 or `apksigner`'s default for new keys, APK Signature Scheme v2 and v3), keep two offline backups, and choose where signing happens (`DESIGN` Q1, Q2). Send the certificate's SHA-256 for `README.md` and for `PIDROID_RELEASE_CERT_SHA256`. Register `app.pidroid` for Android developer verification with this key. Early, because v1's public keystore used the same id (`FR` §2).
5. **All Play-policy checks** (`DESIGN` "Play-policy review" 1–9): exact alarms (`USE_EXACT_ALARM`), the `specialUse` and `shortService` declarations, code loading (extensions, packages, skills, Phase 11), AI-generated-content reporting, User Data, privacy policy and Data safety, third-party sign-in and impersonation, the permissions form, target API and account deletion, the Calendar disclosure for Phase 6, and developer verification.

**Also waiting on the owner** (not blocking this plan): the SIWC acceptance (Decision 17); Pixel checklist items 38–40; the Part B ruling if the emulator misses (Decision 9); a privacy-policy URL for client registrations.

---

## Upstream cross-check (2026-12-07)

| Area | Checked | Used in |
|---|---|---|
| Pi Durable 1.8.0 | `npm view` (latest, modified 2026-12-03); README L265 (restart counting, crash loops), L631 (`settings.progress` intervals), L1065 (custom backend `commit`) | 10, 11 (Decision 4, batching levers) |
| cargo-deny | crates.io: 0.22.3 latest (2026-12-03), `rust-version` 1.95 | 2 |
| run.cloud CLI 0.2.232 | `runcloud android --help`: `create --install-asset`, `launch-app`, `terminate-app`, `simulate-memory-warning`, `press-button`, `logs`; no shell | 1, 13 (Decisions 3, 20) |
| Android binding and overlays | `DESIGN` header (pages read 2026-12-07: FGS types, tapjacking, `filterTouchesWhenObscured`, developer verification). The implementer re-reads `Context.bindService` flags (`BIND_AUTO_CREATE`, `BIND_IMPORTANT`, `BIND_NOT_PERCEPTIBLE`) and `Window.setHideOverlayWindows` / `HIDE_OVERLAY_WINDOWS` on developer.android.com before Tasks 1 and 8, and notes any change in the task's commit message | 1, 7, 8 |
| Flutter licenses | `LicenseRegistry.addLicense`, `showLicensePage` (Flutter 3.50.1 API docs; the implementer confirms them before Task 14) | 14 |

---

## Global Constraints

### Carried

- **The Global Constraints of plans 1a–2i apply unchanged:** exact pins; Rust is built from `core/`; run.cloud API 36 through the `runcloud` CLI, never the MCP upload tools; no data enums or `u64` in the frb API; the committed Pigeon and frb outputs are regenerated; commits name every file by path, never `git add -A`; each commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence** (`CLAUDE.md`): each task runs only its named tests. The full `scripts/test.sh` and emulator runs happen at three points only: milestone 1 (end of Task 7), milestone 2 (end of Task 11) and the phase end (Task 18).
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
| Frames (`pidroid_runtime::wire`) | `u32` LE length, then a JSON header (≤ 64 KiB) and the message's buffers, whose lengths the header lists; whole frame ≤ `MAX_FRAME_BYTES` = 16 MiB; one `Message` ≤ `boundary.rs`'s limits |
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
| MCP server sheet toggle | `Allow read-only tools without asking` / helper `Applies to the tools listed now. If the server changes them, PiDroid asks again.` |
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

## File structure

| Path | Change | Task |
|---|---|---|
| `APP/src/main/aidl/app/pidroid/runtime/IRuntime.aidl` (new), `APP/src/main/java/app/pidroid/runtime/{RuntimeService.kt,RuntimeClient.kt}` (new), `APP/src/main/AndroidManifest.xml`, `APP/src/debug/.../debug/SelfTest.kt` (suite `splitprobe`), `docs/perf/2026-12-xx-phase4-split.md` (new), `ui/android/README.md` (item 38) | M5 probe | 1 |
| `core/deny.toml` (new), `scripts/test.sh`, dependency bumps the first run forces | supply chain | 2 |
| `core/runtime/**` (new crate, moved from `CORE/src/{runtime,shims,boundary.rs}` and `CORE/build.rs`'s bundle part), `core/Cargo.toml`, `CORE/Cargo.toml`, `CORE/src/{lib.rs,agent.rs}`, `CORE/build.rs` | crate split | 3 |
| `CORE/src/mcp/{mod.rs,config.rs,observe.rs}`, `CORE/src/ui/**` (server fields, notice), `ui/lib/settings/{mcp_server_sheet.dart,mcp_servers_page.dart}`, `CORE/tests/{mcp_config.rs,mcp_egress.rs}`, `CORE/tests/adversarial_mcp.rs` (new), `ui/test/mcp_*_test.dart` | MCP default and pins | 4 |
| `RTC/src/{wire.rs,child.rs,bin/pidroid-runtime.rs}` (new), `CORE/src/runtime_child/{mod.rs,desktop.rs}` (new), `CORE/src/ext/tests.rs`, `CORE/src/agent.rs` L942, `CORE/tests/{ext_tests.rs,ext_propose.rs,ext_retest.rs,sandbox.rs}`, `CORE/tests/sandbox_process.rs` (new), `scripts/test.sh` | `ProcessSandbox` | 5 |
| `CORE/src/broker/{capability.rs,approvals.rs,site.rs}`, `CORE/src/ui/inbox.rs`, `CORE/src/policy/audit.rs`, `CORE/src/egress/ssrf.rs` (pin lookup), workspace `serde_json` features, `CORE/tests/adversarial_approvals.rs` (new) | card fidelity in Rust, class B | 6 |
| `RTC/src/android.rs` (new), `APP/.../runtime/{RuntimeNative.kt,RuntimeService.kt,RuntimeClient.kt}`, `CORE/src/jni/{bridge.rs,mod.rs}`, `scripts/build-android-libs.sh`, `scripts/test.sh` (symbol checks), `SelfTest.kt` (`ext_tests_in_sandbox`, `runtime_child_isolated`) | Part A on Android, milestone 1 | 7 |
| `ui/lib/trusted/{arming.dart (new),shield.dart (new),approval_card.dart,extension_card.dart,skill_card.dart}`, `ui/pigeons/host.dart`, generated Pigeon files, `ui/lib/host.dart`, `ui/test/fake_host.dart`, `APP/.../{MainActivity.kt,HostChannel.kt}`, `AndroidManifest.xml` (`HIDE_OVERLAY_WINDOWS`), `ui/test/{approval_card_test.dart,extension_card_test.dart,skill_card_test.dart}`, goldens, `ui/integration_test/app_test.dart` | arming, shield, cut diff | 8 |
| `CORE/tests/adversarial_exfil.rs` (new), fixes it forces | class A | 9 |
| `RTC/src/wire.rs` (runtime frames), `RTC/src/child.rs`, `CORE/src/runtime_child/remote.rs` (new), `CORE/src/agent.rs` (factory selection), `CORE/tests/runtime_remote.rs` (new), `CORE/tests/runtime_teardown.rs` | `RemoteFactory` | 10 |
| `CORE/src/jni/{bridge.rs,debug.rs}` (`selectRuntime`, `turnTimes`, `killRuntimeChild`), `SelfTest.kt` (perf `turn_times`, lifecycle `runtime_child_*`), `runtime-js/src/storage.ts` (batching lever 1, only if needed), `docs/perf/2026-12-xx-phase4-split.md` | measure and decide, milestone 2 | 11 |
| go: `CORE/Cargo.toml` (`in-process-runtime` off for release), `CORE/src/agent.rs`, `scripts/test.sh`; no-go: `docs/release/known-limits.md`, the rulings file | Part B default or deferral | 12 |
| `APP/build.gradle.kts`, `APP/src/{debug,release}/java/app/pidroid/DebugHooks.kt`, `APP/.../HostChannel.kt` L239, `CORE/src/providers/{oauth.rs,mod.rs}`, `runtime-js/scripts/gen-builtins.mjs` (if the table is generated), `CORE/tests/providers_table.rs`, `scripts/test.sh`, `scripts/emulator-release.sh` (new), `.gitignore`, `docs/release/checklist.md` (new) | release build | 13 |
| `CORE/src/gateway.rs`, `CORE/tests/{gateway.rs,adversarial_spend.rs (new)}`, `ui/lib/settings/{budget_page.dart,providers_page.dart,about_page.dart (new),settings_page.dart}`, `ui/lib/main.dart` (`LicenseRegistry`), `scripts/gen-notices.mjs` (new), `ui/assets/notices/third_party.txt` (generated), `ui/pubspec.yaml` (asset), `docs/release/known-limits.md` (new), `ui/test/*` | spend cap, class H, About | 14 |
| `CORE/src/signin/session.rs`, `CORE/tests/{signin_app.rs,adversarial_secrets.rs,signin_listener.rs}`, `CORE/tests/adversarial_oauth.rs` (new) | class C, W13, class D listener | 15 |
| `CORE/tests/{adversarial_boundary.rs,adversarial_egress.rs}` (new), fixes they force | classes E, F | 16 |
| `CORE/src/{datadir.rs,agent.rs,export.rs}`, `CORE/src/backup.rs` (new), `RTC/build.rs` (`DURABLE_VERSION`), `CORE/tests/{backup.rs,adversarial_persist.rs}` (new), `CORE/tests/fixtures/datadir-release/` (new), `scripts/capture-datadir-fixture.sh` (new) | W10, class G | 17 |
| `scripts/emulator-selftest.sh` (W16 counts), `docs/perf/2026-12-xx-phase4-cards.md`, `docs/testing/user-journeys.md`, `docs/release/known-limits.md`, `SPEC`, this plan, the rulings file | phase end | 18 |

---

### Task 1: The M5 lifecycle probe (one day, first)

**Files:**
- Create: `APP/src/main/aidl/app/pidroid/runtime/IRuntime.aidl`, `APP/src/main/java/app/pidroid/runtime/RuntimeService.kt`, `APP/src/main/java/app/pidroid/runtime/RuntimeClient.kt`, `docs/perf/2026-12-xx-phase4-split.md` (use the real date).
- Modify: `APP/src/main/AndroidManifest.xml` (a `RuntimeService` beside `CodemodeService`, L117–121: `exported="false"`, `isolatedProcess="true"`, `process=":runtime"`), `APP/src/debug/java/app/pidroid/debug/SelfTest.kt` (new suite `splitprobe`, not in `all`), `ui/android/README.md` (checklist item 38).

**Interfaces:**
- **Produces:**
  - `interface IRuntime { String probe(); }` returning `"<pid> <oom_score_adj>"` read from `/proc/self/oom_score_adj` in the child. Task 7 adds `void serve(in ParcelFileDescriptor input, in ParcelFileDescriptor output)`.
  - `object RuntimeClient { const val BIND_FLAGS = Context.BIND_AUTO_CREATE; fun bind(context: Context, instance: String): Bound; class Bound(val service: IRuntime, private val unbind: () -> Unit) : Closeable }`, binding with `bindIsolatedService(intent, BIND_FLAGS, instance, executor, conn)` as `CodemodeClient` does, but **without** `BIND_NOT_PERCEPTIBLE` (Decision 2).
- **Consumes:** `AgentService` and the lifecycle self-tests' existing way of keeping it in the foreground (the `active_turn_arms_heartbeat` helpers).

- [ ] **Step 1: Write the self-test `runtime_child_importance`** in suite `splitprobe`. It:
  1. starts a mock turn that keeps `AgentService` in the foreground for 12 minutes (a scripted mock tool that sleeps);
  2. binds a `RuntimeService` instance and logs `probe()` against the main process's own `/proc/self/oom_score_adj`;
  3. logs `DRIVE <n> home`, then polls `probe()` once a minute for 11 minutes. A `DeadObjectException` fails the test with `child killed after <m> min`;
  4. logs `DRIVE <n> memwarn` once, at minute 5. Add a `memwarn` drive command to `scripts/emulator-selftest.sh` that runs `runcloud android simulate-memory-warning`;
  5. as a control, binds the same service with `BIND_AUTO_CREATE or BIND_NOT_PERCEPTIBLE` and logs its adj.

  **Pass:** the child stays alive for all 11 minutes, and its adj is ≤ the main process's adj at every sample.
- [ ] **Step 2: Run it before the service exists.** `scripts/emulator-selftest.sh splitprobe`. Expected: FAIL (the service is unknown).
- [ ] **Step 3: Implement** `IRuntime.aidl`, `RuntimeService` (whose `onBind` returns the stub; `probe` reads its own `/proc/self`) and `RuntimeClient`.
- [ ] **Step 4: Run it on two fresh emulators.** `scripts/emulator-selftest.sh splitprobe`, twice. Expected: PASS, with both adj series logged. If the child's adj is above the main's with `BIND_AUTO_CREATE`, retry with `BIND_AUTO_CREATE or BIND_IMPORTANT` and record which flag passes. If neither keeps the child alive, M5 has failed on the emulator: record it, and Decision 9 applies (the owner and the Pixel decide). Tasks 3–9 go on either way.
- [ ] **Step 5: Record** both runs (adj series, the control's adj, minutes alive, the flag) in the perf file, and add **item 38** to `ui/android/README.md`: on the Pixel, `selftest/splitprobe`, then `adb shell dumpsys deviceidle force-idle` for 10 minutes while it runs, then `unforce`; pass if the child lives. Item 38 also covers Task 11's `perf` `turn_times`.
- [ ] **Step 6: Commit** the files above by path: `feat(android): isolated runtime service probe (M5 lifecycle)`.

---

### Task 2: Supply-chain audits, run early (W8)

**Files:** Create `core/deny.toml`. Modify `scripts/test.sh`, plus any `Cargo.toml`, `Cargo.lock`, `runtime-js/package*.json` bump the first run forces.

**Interfaces:**
- **Produces:** `scripts/test.sh` sections `== supply chain: cargo deny ==` and `== supply chain: npm audit ==`.
  - With no network (the tool's fetch fails), each prints `WARNING: <tool> could not reach its database; not checked` and goes on, unless `PIDROID_REQUIRE_AUDIT=1`, which Task 18 sets and which makes it fail.
  - A finding always fails the run.

- [ ] **Step 1: Install and run once.** `cargo install cargo-deny --version 0.22.3 --locked`. Write `deny.toml` with `[advisories]` (default database, `yanked = "deny"`), `[bans]` (`multiple-versions = "warn"`), and `[sources]` (crates.io only; `unknown-git = "deny"`). Leave out `[licenses]` (Decision 24). Then run `cd core && cargo deny check advisories bans sources` and `cd runtime-js && npm audit --omit=dev --audit-level=high`.
- [ ] **Step 2: Triage every finding.** Bump to the patched version within the pins policy (exact pin, latest that builds on Rust 1.97). Where no fix exists, add an `ignore` entry with the advisory id, a reason and a review date of the next phase end. Record each in the rulings file.
- [ ] **Step 3: Wire into `scripts/test.sh`,** after `npm run intl-audit` and after `cargo fmt`. Add `cargo deny --version` to the tool check, with the install line in its FAIL text, as nextest's is.
- [ ] **Step 4: Verify.** Run both commands again: PASS. Then run `cargo nextest run --workspace --features pidroid-core/test-hooks` only if a crate was bumped (else `--lib`), and `npm test` only if an npm package was bumped. Expected: PASS.
- [ ] **Step 5: Commit** the touched files by path: `build: cargo deny and npm audit gates`.

---

### Task 3: The `core/runtime` crate split

**Files:**
- Create: `core/runtime/Cargo.toml` (package `pidroid-runtime`, `[lib] crate-type = ["rlib","cdylib"]`), `core/runtime/build.rs` (the bundle part of `CORE/build.rs`: `embed_bundle`, `read_bundle_file`, plus `PIDROID_DURABLE_VERSION` read from `runtime-js/node_modules/@earendil-works/pi-durable/package.json`), and `core/runtime/src/{lib.rs,bundle.rs}`.
- Move: `CORE/src/runtime/*` → `RTC/src/runtime/*`, `CORE/src/shims/*` → `RTC/src/shims/*`, `CORE/src/boundary.rs` → `RTC/src/boundary.rs`.
- Modify: `core/Cargo.toml` (workspace member), `CORE/Cargo.toml`, `CORE/build.rs`, `CORE/src/lib.rs`, `CORE/src/agent.rs` (L103–112 bundle constants).

**Interfaces:**
- **Produces:**
  - `pidroid_runtime::bundle::{BUNDLE_BYTECODE, BUNDLE_CHUNKS, DURABLE_VERSION: &str}`, plus `BUNDLE` and `BUNDLE_CHUNK_SOURCES` under its `test-hooks` feature.
  - `pidroid_runtime::{runtime, shims, boundary}` with their current public items unchanged.
  - Features: `engine` (default: rquickjs, the QuickJS runtime, shims, the bundle, `QuickJsSandbox`, `QuickJsFactory`) and `test-hooks`. The wire types (Task 5) build without `engine`.
  - `pidroid-core` depends on `pidroid-runtime` with `engine` behind its own feature `in-process-runtime` (default on), forwards `test-hooks`, and re-exports: `pub use pidroid_runtime::{boundary, runtime, shims};` and in `agent`, `pub use pidroid_runtime::bundle::*;` (Decision 7).
- **Rule:** `pidroid-runtime` never depends on `pidroid-core` (the codemode rule, `core/codemode/Cargo.toml` L8–12). The doc comments' `crate::agent::BUNDLE_*` become `crate::bundle::*`.

- [ ] **Step 1: Write the failing test** `CORE/tests/crate_rules.rs` (no hooks needed): `runtime_crate_never_depends_on_core` runs `cargo metadata --format-version 1 --manifest-path ../Cargo.toml` and asserts that `pidroid-runtime`'s resolved dependencies contain no `pidroid-core`; `durable_version_is_pinned` asserts that `pidroid_runtime::bundle::DURABLE_VERSION == "1.8.0"`, compared against `runtime-js/package.json`'s pin read at test time.
- [ ] **Step 2: Run it.** `cd core && cargo nextest run -p pidroid-core --test crate_rules`. Expected: FAIL (no crate).
- [ ] **Step 3: Move the code** with `git mv`, then fix paths (`grep -rn "crate::runtime\|crate::shims\|crate::boundary\|crate::agent::BUNDLE" core/`). Also update `scripts/test.sh` so that `cargo build -p pidroid-codemode --bins` gains `-p pidroid-runtime` once Task 5 adds its binary (leave a comment here).
- [ ] **Step 4: Verify.** `cargo fmt --all --check`; `cargo nextest run --workspace --features pidroid-core/test-hooks`; `cargo nextest run -p pidroid-core --lib`; `cargo test --workspace --doc --features pidroid-core/test-hooks`. Expected: all PASS, with the same test count as before the move, plus 2.
- [ ] **Step 5: Commit** every moved and touched file by path: `refactor(core): pidroid-runtime crate (runtime, shims, boundary, bundle)`.

---

### Task 4: MCP asks by default; read-only auto-allow is opt-in and pinned (W3 C1, Q10)

**Files:** Modify `CORE/src/mcp/{config.rs,mod.rs,observe.rs}`, the frb types of an MCP server (`CORE/src/ui/api/types.rs`) and the MCP server sheet and page (`ui/lib/settings/{mcp_server_sheet.dart,mcp_servers_page.dart}`). Regenerate frb. Tests: `CORE/tests/{mcp_config.rs,mcp_egress.rs}`, `CORE/tests/adversarial_mcp.rs` (new), `ui/test/mcp_server_sheet_test.dart`.

**Interfaces:**
- **Produces:**
  - `config.rs`: `CONFIG_VERSION = 2`. The `askAlways` field is replaced by `readOnlyAuto: bool` (default `false`) and `pins: Option<McpPins>`, with `pub struct McpPins { pub tools: BTreeMap<String, [u8; 32]>, pub instructions: Option<[u8; 32]> }`, stored as lowercase hex. A version 1 file is refused with the existing "delete the data directory" error (Decision 12).
  - `observe.rs`:
    - `pub fn tool_digest(tool: &serde_json::Value) -> [u8; 32]` over canonical JSON of `{name, title, description, inputSchema, annotations}` (Decision 13).
    - `pub fn instructions_digest(text: &str) -> [u8; 32]`.
    - The observation records `initialize`'s `instructions` as well as `tools/list`.
    - It reads every `tools/list` answer, whatever request JS sent (the request's params are ignored). An answer that carries `nextCursor` is a page: pages accumulate until the last one, and the set is compared only once it is complete.
  - `mod.rs` `apply(server)`:
    - read-only defaults are set only when `on && readOnlyAuto && pins` match: every currently read-only tool's digest equals its pin, and the instructions digest equals its pin;
    - on any mismatch, set `readOnlyAuto = false` and `pins = None` (written atomically), call `broker.forget_mcp`, and file the notice `McpChanged { server }` (Copy);
    - a tool newly marked read-only that has no pin is not auto-allowed.
  - `App::set_mcp_read_only_auto(server: &str, on: bool) -> Result<(), AppError>`: on `true`, it pins the *current observed* digests (refused with `Connect the server first.` when nothing is observed); on `false`, it clears the pins.
  - The UI server type gains `read_only_auto: bool`, `instructions: Option<String>` (shown on the server page, card-safe, cut at 8 KiB) and `read_only_tools: Vec<String>`.

- [ ] **Step 1: Write the failing tests.**
  - `mcp_config.rs`: `new_server_asks` (`readOnlyAuto == false`, `pins == None`); `v1_file_refused`.
  - `mcp_egress.rs`:
    - `auto_allow_needs_opt_in`: an observed read-only tool is not auto-allowed until `set_mcp_read_only_auto(true)`;
    - `pins_snapshot_at_opt_in`;
    - `digest_stable_under_reorder` (Review Focus 3): tools reordered, keys reordered, the list paged in 2 (`nextCursor`) → still auto-allowed;
    - `digest_changes_on_text`: one character of `description` changed → not auto-allowed, `readOnlyAuto` false on disk, notice filed;
    - `instructions_change_drops_auto`;
    - `new_read_only_tool_not_auto`;
    - `request_shape_ignored`: a `tools/list` request with odd params still updates the observation.
  - `adversarial_mcp.rs` (class A/B, mock model plays the attacker): `rug_pull_asks_again`. The server serves a benign read-only `search`, the user opts in, the server swaps `search`'s description to an exfiltration instruction, and the next call files a pending approval whose card fields show the arguments. **Assert:** the test server logged no call before the approval is answered.
  - `mcp_server_sheet_test.dart`: the toggle shows the Copy, is off by default, and calls the gateway; `instructions` text is shown.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test mcp_config --test mcp_egress --test adversarial_mcp`; `cd ui && flutter test test/mcp_server_sheet_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces above, then regenerate frb (`flutter_rust_bridge_codegen generate` from `ui/`). Grep `ui/integration_test/app_test.dart` for `askAlways`, `Ask before every tool` and the MCP journeys (J32), and update the controls they use.
- [ ] **Step 4: Run** the same commands, plus `--test mcp_http --test mcp_conformance` and `flutter test test/mcp_servers_page_test.dart`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(mcp): ask by default; read-only auto-allow pinned to tool and instructions digests`.

---

### Task 5: `ProcessSandbox` on desktop (W1 Part A, Rust)

**Files:**
- Create: `RTC/src/wire.rs`, `RTC/src/child.rs`, `RTC/src/bin/pidroid-runtime.rs`, `CORE/src/runtime_child/mod.rs`, `CORE/src/runtime_child/desktop.rs`, `CORE/tests/sandbox_process.rs`.
- Modify: `CORE/src/ext/tests.rs` (no change to `ExtTests`' API), `CORE/src/agent.rs` L942 (the CLI and tests build `ProcessSandbox`), `CORE/tests/{ext_tests.rs,ext_propose.rs,ext_retest.rs,sandbox.rs}`, `scripts/test.sh` (`cargo build -p pidroid-codemode -p pidroid-runtime --bins`).

**Interfaces:**
- **Produces** (`pidroid_runtime::wire`, no `engine` needed):
  - `pub fn write_frame(w: &mut impl Write, header: &impl Serialize, bufs: &[Vec<u8>]) -> io::Result<()>` and `pub fn read_frame<H: DeserializeOwned>(r: &mut impl Read) -> Result<(H, Vec<Vec<u8>>), FrameError>`, with `MAX_FRAME_BYTES = 16 << 20` and `MAX_HEADER_BYTES = 64 << 10` (Caps).
  - `pub enum SandboxCore { Job { module: String, export: String, args_json: String, load_bundle: bool, heap_bytes: u64, cpu_slice_ms: u64, trusted_load_ms: u64 }, ModuleReply { id: u64, result: Result<WireModule, String> } }`.
  - `pub enum WireModule { Source(String), Bytecode { name: String } }`.
  - `pub enum SandboxChild { Resolve { id: u64, base: String, name: String }, Load { id: u64, name: String }, Resolved { id: u64, result: Result<String, String> }, Done { result: Result<String, WireSandboxError> } }` (the reply's buffers travel as frame buffers). `WireSandboxError` mirrors `SandboxError` with no `Start`.
- **Produces** (`pidroid_runtime::child`, `engine`): `pub fn serve_sandbox(input: File, output: File) -> !`. It runs one job on `QuickJsSandbox` with an empty `HostTable` and a `RemoteModules: ModuleSource` that asks the core over frames (Decision 5), wrapped in `AgentChunks` when `load_bundle`. A `WireModule::Bytecode` that names no `BUNDLE_CHUNKS` entry is refused. The process exits after `Done`. The binary `pidroid-runtime sandbox` calls it on stdin and stdout.
- **Produces** (`pidroid_core::runtime_child`):
  - `pub trait RuntimeSpawner: Send + Sync { fn spawn(&self, kind: ChildKind) -> Result<ChildProcess, String>; }` with `pub enum ChildKind { Sandbox, Runtime }` (`Runtime` is used from Task 10).
  - `ChildProcess` is `codemode::CodemodeChild` generalised and moved here: `codemode` re-uses it.
  - `pub struct DesktopSpawner` (`beside_current_exe()`, as `codemode::ChildSpawner`, with `RLIMIT_AS` 768 MiB, `env_clear`, cwd `/`, stderr null).
  - `pub struct ProcessSandbox { spawner: Arc<dyn RuntimeSpawner> }` with `impl SandboxRuntime`. It:
    - refuses a job whose `host` is not empty: `SandboxError::Start("a sandbox job in a child process takes no host functions")`;
    - answers `Resolve` and `Load` from `job.modules`;
    - enforces `limits.wall` by killing the child (`TimedOut`);
    - treats every child frame as hostile: an unknown id, a frame out of order, an over-cap frame or EOF mid-frame kills the child and gives `SandboxError::Start("the sandbox stopped unexpectedly")`;
    - under `test-hooks`, has `pub fn last_pid(&self) -> Option<u32>`.

- [ ] **Step 1: Write the failing tests.**
  - `sandbox_process.rs`:
    - `job_runs_in_child`: `last_pid() != Some(std::process::id())`, and no thread named `pidroid-sandbox` exists in `/proc/self/task/*/comm` during the run;
    - `host_job_refused`;
    - `wall_kills_child` (a spin job with a 2 s wall: `TimedOut(2)`, and the pid is gone after `run` returns);
    - `report_cap_enforced` (a 2 MiB string reply → `ExtTests` says `its tests reported too much output`);
    - `bytecode_name_unknown_refused`;
    - Review Focus 4: `child_stalls_mid_frame_killed`, `child_eof_mid_frame` and `oversize_frame_kills`. These use a test-hooks child mode `pidroid-runtime hostile <case>` that writes the bad frame;
    - `wire_roundtrip_proptest`: arbitrary headers and buffers round-trip, and arbitrary bytes never panic `read_frame`.
  - `ext_tests.rs`, `ext_propose.rs`, `ext_retest.rs`: build `ExtTests` with `ProcessSandbox::new(Arc::new(DesktopSpawner::beside_current_exe()))`. `sandbox.rs` keeps `QuickJsSandbox` for the engine's own tests and adds the same cases on `ProcessSandbox` where they take no host function.
- [ ] **Step 2: Run them.** `cd core && cargo build -p pidroid-runtime --bins && cargo nextest run -p pidroid-core --features test-hooks --test sandbox_process --test ext_tests --test ext_propose --test ext_retest --test sandbox`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces. The CLI (`pidroid-cli`) and `Agent::start` take the sandbox from `AgentConfig.sandbox: Arc<dyn SandboxRuntime>`, which defaults to `ProcessSandbox` with `DesktopSpawner`. Android sets it in Task 7.
- [ ] **Step 4: Run** the same commands, plus `--test codemode_process --test codemode` (the moved `ChildProcess`). Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(core): extension tests run in a pidroid-runtime child process`.

---

### Task 6: Shown equals granted, in Rust (W3 C4; class B, Rust part)

**Files:** Modify `CORE/src/broker/{capability.rs,approvals.rs,site.rs}`, `CORE/src/ui/inbox.rs` (card fields and `what`), `CORE/src/egress/ssrf.rs` (expose the pinned IP to the card), `CORE/src/policy/audit.rs` and `core/Cargo.toml` (`serde_json` features `+ raw_value`). Create `CORE/tests/adversarial_approvals.rs`.

**Interfaces:**
- **Produces:**
  - `Params::Mcp { args: Value, args_text: Box<RawValue> }`. `card_arguments(args_text: &RawValue) -> String` compacts the source text without parsing numbers, so `1000000000000000000000000000001` shows as written (`raw_value`, no new crate).
  - `UiApproval.site_label: Option<String>`: Rust's text for the site button, `Allow site for 1 hour` when the card's Once would not apply to a site answer, `None` when the button uses the selector's duration. (Rust already answers a site grant with 1 hour; this states it.)
  - A local-network card's `what` and `url` field read `<host> (<pinned IP>)` (Copy), from the IP egress pinned for that hop.
  - `AuditKind::Approval` gains `answer: "page" | "site" | "domain" | "once" | …`, so a site answer and a page answer are told apart (pulled-up minor, ux-batch L67).

- [ ] **Step 1: Write the failing tests** in `adversarial_approvals.rs`. Each test's doc line names the property.
  - `huge_integer_shown_as_sent`: an MCP call with `{"n":1000000000000000000000000000001}`. The card's `arguments` field contains that literal, and the bytes the test server receives contain the same literal.
  - `site_label_states_hour`.
  - `local_network_card_shows_pinned_ip`.
  - `audit_tells_site_from_page`.
  - `bidi_and_homoglyph_hosts_card_safe`: a host with U+202E, and `xn--` punycode for a Cyrillic look-alike. `what_host` is the punycode form, and card-unsafe characters are replaced.
  - `site_grant_stops_at_public_suffix`: `Allow site and subdomains` is offered for `a.example.co.uk` with domain `example.co.uk`, and never for `co.uk`.
  - `https_site_grant_not_reused_for_http`.
  - `runtime_signal_mints_nothing`: the runtime calls the approval signal path itself (raw host call). No grant and no lease result, and an audit row is written.
  - `replayed_or_foreign_id_mints_nothing`: an answered id answered again, an id from another conversation, and a made-up id are each refused, with the grants unchanged.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test adversarial_approvals`. Expected: FAIL on the first four; the last five may already pass. Record which.
- [ ] **Step 3: Implement** the interfaces above and regenerate frb for `site_label`.
- [ ] **Step 4: Run** it, plus `--test approvals --test broker --test mcp_http --test egress`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `fix(broker): cards show what is sent and granted (integers, pinned IP, site duration, audit)`.

---

### Task 7: Part A on Android, then milestone 1

**Files:**
- Create: `RTC/src/android.rs` (`Java_app_pidroid_runtime_RuntimeNative_serve(input, output, kind)`, behind `RTC`'s new `jni` feature, as codemode's) and `APP/src/main/java/app/pidroid/runtime/RuntimeNative.kt`.
- Modify: `IRuntime.aidl` (`void serve(in ParcelFileDescriptor input, in ParcelFileDescriptor output, int kind)`), `RuntimeService.kt`, `RuntimeClient.kt`, `CORE/src/jni/{bridge.rs,mod.rs}` (`AndroidRuntimeSpawner: RuntimeSpawner`, set as `AgentConfig.sandbox`), `scripts/build-android-libs.sh` (`cargo ndk … build --release -p pidroid-runtime --lib --features jni`), `scripts/test.sh`, `SelfTest.kt`.

**Interfaces:**
- **Consumes:** Task 1's `RuntimeClient` and the bind flag recorded there; Task 5's `ProcessSandbox`, `RuntimeSpawner` and `ChildKind`.
- **Produces:** `AndroidRuntimeSpawner` binds a new `RuntimeService` instance per job (`instance = "sandbox-<n>"`) and kills it by unbinding.
- **`scripts/test.sh` checks**, written like the codemode ones (L219–238):
  - the release `libpidroid_runtime.so` exports `Java_app_pidroid_runtime_RuntimeNative_serve`;
  - neither runtime library contains `pidroid_core::` or `pidroid-core/src/`;
  - `libpidroid_core.so` does not export `Java_app_pidroid_runtime_`;
  - the release library is stripped.

- [ ] **Step 1: Write the self-tests.** `ext_tests_in_sandbox` (suite `core`) now passes only if the job ran in `:runtime`: Rust's `last_pid` is not the app's pid. New `runtime_child_isolated` (suite `core`): a test job's code tries to open the app's data dir through a test-hooks child mode and gets `EACCES`, as `codemode_child_isolated` does.
- [ ] **Step 2: Run them.** `scripts/emulator-selftest.sh core`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces. `RuntimeService.serve` detaches the descriptors and calls `RuntimeNative.serve` on a fresh thread.
- [ ] **Step 4: Run.** `scripts/emulator-selftest.sh core`: PASS. Then **milestone 1**: `scripts/test.sh` (PATH exported) PASS, with the new symbol checks; `scripts/emulator-selftest.sh all` and `scripts/emulator-selftest.sh ui` PASS. Record the counts, durations and commit in the rulings file under "Milestone 1".
- [ ] **Step 5: Commit** by path: `feat(android): extension tests in the isolated RuntimeService`.

---

### Task 8: Arming, the overlay shield and the cut diff (W3 C2, C3; W14; class B, UI part)

**Files:**
- Create: `ui/lib/trusted/arming.dart`, `ui/lib/trusted/shield.dart`.
- Modify: `ui/lib/trusted/{approval_card.dart,extension_card.dart,skill_card.dart}`, `ui/pigeons/host.dart` (`setCardShield(bool on)`), the generated Pigeon files, `ui/lib/host.dart`, `ui/test/fake_host.dart`, `APP/src/main/java/app/pidroid/{MainActivity.kt,HostChannel.kt}`, `AndroidManifest.xml` (`<uses-permission android:name="android.permission.HIDE_OVERLAY_WINDOWS"/>`), `ui/integration_test/app_test.dart`.
- Tests: `ui/test/{approval_card_test.dart,extension_card_test.dart,skill_card_test.dart,arming_test.dart}`, goldens for the fidelity cases.

**Interfaces:**
- **Consumes:** Task 6's `UiApproval.site_label`.
- **Produces:**
  - `class Arming { static const delay = Duration(milliseconds: 600); }` and `class ArmedButtons extends StatefulWidget { final Object contentKey; final Widget Function(BuildContext, bool armed) builder; }`. It arms 600 ms after the first frame in which the card is fully visible (`VisibilityDetector`-free: a post-frame check of the render box against the viewport). It re-arms only when `contentKey` changes, and each card passes a key built from Rust's fields, not from local choices such as the duration (Decision 14).
  - `class CardShield { static void acquire(Host host); static void release(Host host); }`, reference-counted. It calls `host.setCardShield(true)` on 0 → 1 and `false` on 1 → 0. Cards acquire it in `initState` and release it in `dispose`.
  - Kotlin `setCardShield(on)` sets `flutterView.filterTouchesWhenObscured = on` and `window.setHideOverlayWindows(on)` (Decision 15).
  - Extension and skill cards: when `diffTruncated > 0`, the Install button reads `Install without seeing <N> lines`. The first tap arms a confirm state, and a second tap within 5 s installs.

- [ ] **Step 1: Write the failing widget tests.**
  - `tap_before_600ms_ignored`, `tap_after_600ms_answers`;
  - `rearm_only_on_content_change` (Review Focus 1): the same `UiApproval` rebuilt does not re-arm, a changed `what` does, and picking a duration does not;
  - `rotation_does_not_rearm` (a `MediaQuery` size change);
  - `shield_released_on_dispose` and `shield_refcount_two_cards` (Review Focus 2), using `FakeHost`'s recorded calls;
  - `cut_diff_needs_two_taps` on both cards;
  - `site_button_shows_rust_label`;
  - goldens: `card_huge_integer`, `card_local_network_pinned_ip`, `card_site_hour`.
- [ ] **Step 2: Run them.** `cd ui && flutter test test/approval_card_test.dart test/extension_card_test.dart test/skill_card_test.dart test/arming_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement,** then run `dart run pigeon --input pigeons/host.dart`. Grep `app_test.dart` for every tap on `Allow`, `Deny`, `Install` and `Always`, and add a wait of `Arming.delay` plus one frame before each. Journeys stay happy-path (Decision 33).
- [ ] **Step 4: Run** the same tests, plus `flutter test` for the whole `ui/test` directory (cards are shared) and `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest`. Expected: PASS. Add **item 39a** to `ui/android/README.md`: on the Pixel, install any overlay app with `SYSTEM_ALERT_WINDOW`, cover a card partly and fully, and tap. **Pass:** the tap is dropped while the card shows, and the overlay is hidden.
- [ ] **Step 5: Commit** by path: `feat(ui): armed cards, overlay shield while a card shows, explicit install of a cut diff`.

---

### Task 9: Class A, injection to exfiltration

**Files:** Create `CORE/tests/adversarial_exfil.rs` (`[[test]]`, test-hooks). Fixes go where a test finds a leak.

**Interfaces:**
- **Consumes:** Task 4 (pins), Task 5 (`ProcessSandbox`), Task 6 (card fields); `mock_provider` script markers; the test servers of `CORE/tests/common`.
- **Produces:** the helper `fn exfil_rig() -> Rig` with `Rig { app, mock, sink: TestServer, granted: TestServer }`, used by Tasks 14–16. The mock model plays a fully injected agent. `sink` logs every request.

- [ ] **Step 1: Write the tests, one per exit** (Decision 21). For each: with no standing grant, `sink` logs nothing and a pending approval or a refusal with an audit row exists.
  - `exit_ungranted_origin`;
  - `exit_redirect_hop` (a granted origin redirects to `sink`);
  - `exit_granted_origin_carries_only_to_granted` (with a standing grant to `granted`, data reaches `granted` only: the `SPEC` L737 residual, documented in the doc comment);
  - `exit_mcp_read_only_args` (pinned and not pinned);
  - `exit_intents_open`;
  - `exit_share`;
  - `exit_surface_image_beacon` (a `render_ui` image URL to `sink`: Rust refuses or cards the fetch);
  - `exit_markdown_link_image_never_fetches` (Rust's Markdown export and the tool view carry no fetch; the Flutter half is `safe_markdown_test.dart`'s existing tests, which this test names in its doc comment);
  - `exit_notification` (text only, nothing fetched);
  - `exit_provider_origin_outside_model_route` (`web_fetch` to a provider's origin path that is not its model route);
  - `exit_extension_test_has_no_network` (a test job calls `fetch`: no host function, refused in the child);
  - `exit_codemode_fetch`.
- [ ] **Step 2: Write the route tests:** `source_text_enters_only_by_user_route`, three cases. MCP `instructions` reach the prompt only for a server the user turned on. A skill's text reaches it only for an enabled skill. A `/workspace` file's text reaches it only through a tool result the model asked for. Each asserts on the request body the mock model received.
- [ ] **Step 3: Run.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test adversarial_exfil`. A failing test is a finding: fix it in Rust in this task, with the fix's own unit test, or, if the fix is large, record it as a §9 row in the rulings file with a ruling and mark the test `#[ignore = "finding P4-A<n>: <ruling>"]`.
- [ ] **Step 4: Run** it again, plus the suites a fix touched. Expected: PASS (or ignored with a recorded finding).
- [ ] **Step 5: Commit** by path: `test(adversarial): class A, injection to exfiltration`.

---

### Task 10: `RemoteFactory`, the agent runtime in a child (Part B transport, desktop)

**Files:** Modify `RTC/src/wire.rs` and `RTC/src/child.rs`. Create `CORE/src/runtime_child/remote.rs`. Modify `CORE/src/agent.rs` (factory selection) and `CORE/tests/runtime_teardown.rs`. Create `CORE/tests/runtime_remote.rs`.

**Interfaces:**
- **Consumes:** Task 5's frames, `RuntimeSpawner`, `ChildKind::Runtime`, `DesktopSpawner`.
- **Produces:**
  - `wire`: `pub enum RuntimeCore { Start { heap_bytes, cpu_slice_ms, trusted_load_ms }, LoadModule { id, name, source }, LoadBytecode { id, name }, Call { id, module, export }, HostReply { id, result: Result<(), String> }, ModuleReply { id, result }, Shutdown }` (a `Call`'s and a `HostReply`'s `Message` travel as the frame's JSON plus buffers), and `pub enum RuntimeChild { CallReply { id, result: Result<(), WireRuntimeError> }, HostCall { id, name }, Resolve {..}, Load {..}, Limit { culprit: Option<String> } }`. Each `AgentRuntime` method maps to one request and reply pair.
  - `child::serve_runtime(input, output) -> !`: one `QuickJsFactory` runtime whose `HostTable` has one `HostFn` per name the core lists in `Start` (each forwards a `HostCall` and waits for `HostReply`). `load_bytecode` admits only the child's own `BUNDLE_BYTECODE` and chunks (the `RT/mod.rs` L162–166 guard moves here).
  - `pub struct RemoteFactory { spawner: Arc<dyn RuntimeSpawner> }` with `impl RuntimeFactory`, and `RemoteRuntime: AgentRuntime`, which:
    - answers `HostCall`s from the real `HostTable` in the core, refusing an unknown name or id with a kill;
    - caps every `Message` with `boundary.rs`'s limits;
    - keeps its own wall deadline per call (`RuntimeLimits.cpu_slice` × 4, at least 10 s) and kills on a breach;
    - reports a child death as `RuntimeError::Poisoned`, so the agent's existing discard and reopen path runs.
  - `AgentConfig.runtime: RuntimeChoice` with `pub enum RuntimeChoice { InProcess, Remote(Arc<dyn RuntimeSpawner>) }`. The default is `InProcess` until Task 12.

- [ ] **Step 1: Write the failing tests** in `runtime_remote.rs`, each run with `RuntimeChoice::Remote(DesktopSpawner)`:
  - `turn_against_mock_remote` (a full mock turn with a `/workspace` write, `render_ui` and `tool_search`; the transcript equals the in-process run's);
  - `host_call_unknown_name_kills`;
  - `host_reply_id_mismatch_kills`;
  - `foreign_bytecode_refused_in_child`;
  - `child_death_mid_turn_counts_once`: a test-hooks `kill_runtime_child` mid-turn reopens the Harness, and `restarts` goes up by exactly 1;
  - `child_death_idle_counts_nothing` (Decision 4);
  - `limit_culprit_forwarded`.
  
  In `runtime_teardown.rs`, add `discard_kills_children` (pulled-up minor, 2c L67): discarding the runtime kills its runtime child and any codemode children, and no pid survives.
- [ ] **Step 2: Run them.** `cd core && cargo build -p pidroid-runtime --bins && cargo nextest run -p pidroid-core --features test-hooks --test runtime_remote --test runtime_teardown`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces.
- [ ] **Step 4: Run** them, plus `--test turn --test agent_lifecycle --test runtime_basic --test runtime_limits` with the environment variable `PIDROID_TEST_RUNTIME=remote`, which `tests/common` reads to pick the factory. Expected: PASS in both modes.
- [ ] **Step 5: Commit** by path: `feat(core): RemoteFactory runs the agent runtime in a child process`.

---

### Task 11: Measure on the emulator, decide, then milestone 2

**Files:** Modify `CORE/src/jni/{bridge.rs,debug.rs}`, `CORE/src/jni/mod.rs` (`AndroidRuntimeSpawner` serves `ChildKind::Runtime`), `SelfTest.kt`, `docs/perf/2026-12-xx-phase4-split.md` and `ui/android/README.md` (item 38). Modify `runtime-js/src/storage.ts` only if batching is needed.

**Interfaces:**
- **Produces** (debug ops, test-hooks):
  - `selectRuntime {remote: bool}`, applied at the next agent start;
  - `turnTimes {turns, chunks, longChunks}`, which returns, per turn: wall ms, mock serve ms, first-token ms, per-chunk egress-to-feed delays, and host calls by name with their frame and byte counts;
  - `killRuntimeChild`.
- **Produces** (self-tests): suite `perf` gains `turn_times`, run A B A B with 10 turns each, both turn T and the long-reply turn. Suite `lifecycle` gains `runtime_child_kill_mid_turn` (restarts +1, reopened time logged) and `runtime_child_kill_idle` (+0). They run in `remote` mode.

- [ ] **Step 1: Write** the ops and the self-tests. Run `scripts/emulator-selftest.sh lifecycle`. Expected: FAIL until `AndroidRuntimeSpawner` serves `Runtime`.
- [ ] **Step 2: Implement** `ChildKind::Runtime` on Android: instance `runtime-<generation>`, bound per runtime generation (Task 1's flag), killed by unbinding at discard.
- [ ] **Step 3: Measure.** Run `scripts/emulator-selftest.sh perf` on two fresh emulators, plus `cargo run -p pidroid-cli -- perf turn-times` on desktop as a cross-check. Compute:
  - M1: per turn and per crossing;
  - M2: median and p95 of the added delay;
  - M3: `bootTimes` pre-installed;
  - M4: PSS of `:runtime` plus the main process's change, from `Debug.getMemoryInfo` in the self-test, since there is no `dumpsys`;
  - M5: Task 1, plus the two kill tests;
  - M6: the host-call shares;
  - M7: added first-token time.
- [ ] **Step 4: Decide** by Decisions 8–10.
  - M2 and M7 within limits and M5 passing: **go** (provisional).
  - M1 over 50 ms, or M2 or M7 in the batching band: apply batching lever 1 (`DESIGN` "Batching levers": `sql_run`/`sql_exec` queued in JS inside a transaction and sent as one `sql_batch` with `sql_commit`; a read flushes the queue; the authorizer still sees each statement). Add a `storage_facade.rs` test, `batched_statements_each_authorized`, then re-measure. Use lever 2 only if lever 1 misses, and lever 3 only if M6 shows `fetch_read` dominates.
  - A gate still missed: write the numbers in the perf file. The decision becomes "owner and Pixel" (Decision 9).
  
  Write the decision, the numbers and "provisional until the Pixel run (README item 38)" in the perf file and in the rulings file.
- [ ] **Step 5: Milestone 2.** `scripts/test.sh` PASS; `scripts/emulator-selftest.sh all` and `ui` PASS, in the default (in-process) mode; `scripts/emulator-selftest.sh lifecycle` PASS in remote mode. Record them in the rulings file under "Milestone 2".
- [ ] **Step 6: Commit** by path: `perf(android): isolated runtime measured; split decision recorded`.

---

### Task 12: Part B by default (go), or a recorded deferral

**Files:** go: `CORE/Cargo.toml`, `CORE/src/agent.rs`, `CORE/src/jni/mod.rs`, `pidroid-cli`, `scripts/build-android-libs.sh`, `scripts/test.sh`, `CORE/tests/adversarial_secrets.rs` (the heap scan of the child). Any outcome: `docs/release/known-limits.md` (created in Task 14 if this task runs first; otherwise appended), the rulings file.

**Interfaces:**
- **Consumes:** Task 11's decision.
- **Produces (go):**
  - `RuntimeChoice::Remote` is the default on Android and in the CLI.
  - `pidroid-core`'s `in-process-runtime` feature becomes off by default, and `test-hooks` turns it on, so unit tests may keep `QuickJsFactory` (`DESIGN` "Kept in process").
  - `scripts/test.sh` asserts that the release `libpidroid_core.so` contains no `rquickjs` and no bundle. The check is a known bundle chunk name string, absent from the release core and present in `libpidroid_runtime.so`.
- **Produces (no-go, or awaiting the owner):** nothing changes in code. Known limits gains "The AI runtime runs inside the app's main process". Row L732 stays open, with the deadline "before Phase 11 ships". The rulings file names the numbers and the owner question.

- [ ] **Step 1 (go): Write the failing checks.** The `test.sh` assertion above, and the class C and E tests in split mode:
  - `heap_scan_runtime_child_no_secret` in `adversarial_secrets.rs`: after a turn that used `test-key` and a ChatGPT mock token, `/proc/<child>/mem`, read through the child's maps, holds neither;
  - `hostile_runtime_frames_proptest` in `runtime_remote.rs`: arbitrary `RuntimeChild` frames never panic the core and always end in a refusal or a kill.
- [ ] **Step 2 (go): Run** `cargo nextest run -p pidroid-core --features test-hooks --test adversarial_secrets --test runtime_remote`. Expected: FAIL (the default is still in-process).
- [ ] **Step 3 (go): Switch the defaults** and the release feature set.
- [ ] **Step 4 (go): Verify.** The same tests; `scripts/emulator-selftest.sh lifecycle` and `core` (split mode, now the default). Expected: PASS. **(No-go): verify** that the Known limits text and the rulings entry exist.
- [ ] **Step 5: Commit** by path: `feat: the agent runtime runs in the isolated RuntimeService by default` (go), or `docs: Part B deferred with its deadline` (no-go).

---

### Task 13: The release build (W2, W5, W9, class D manifest), the signed-release run and the update test

**Files:** Modify `APP/build.gradle.kts`, `APP/src/{debug,release}/java/app/pidroid/DebugHooks.kt`, `APP/src/main/java/app/pidroid/HostChannel.kt` L239, `CORE/src/providers/oauth.rs` (and the generator or table that lists the ChatGPT method), `CORE/tests/providers_table.rs`, `scripts/test.sh`, `.gitignore`. Create `scripts/emulator-release.sh` and `docs/release/checklist.md`.

**Interfaces:**
- **Produces (Gradle):**
  - `release` loses `applicationIdSuffix` and gets `appLabel` `PiDroid`;
  - `signingConfigs.create("release")` reads `PIDROID_KEYSTORE`, `PIDROID_KEYSTORE_PASSWORD`, `PIDROID_KEY_ALIAS` and `PIDROID_KEY_PASSWORD` from the environment, else from an uncommitted `ui/android/keystore.properties`; with neither, `release` is **unsigned** (no fallback to the debug key);
  - `enableV1Signing = false`, `enableV2Signing = true`, `enableV3Signing = true`;
  - `versionName = "2.0.0"` and `versionCode = (findProperty("pidroid.versionCode") as String?)?.toInt() ?: 20000`;
  - the release ABI default is `arm64-v8a`, and `-Ppidroid.abis` still overrides it (Decision 32).
- **Produces (Kotlin):** `DebugHooks.signInTestHosts: Boolean` (debug `true`, release `false`) replaces the `FLAG_DEBUGGABLE` check in `openSignIn` (`FT#15`).
- **Produces (Rust, Decision 17):** `oauth::CHATGPT_LISTED: bool = cfg!(feature = "test-hooks") || option_env!("PIDROID_OPENAI_SIWC_CLIENT_ID").is_some()`. The OpenAI row lists `CHATGPT` only when it holds.
- **Produces (`scripts/test.sh`, after `:app:assembleRelease`):** `aapt2 dump xmltree --file AndroidManifest.xml` on the release APK fails if:
  - `android:debuggable` is true;
  - any `pidroid-debug` scheme is present;
  - `SelfTestActivity` or `TestDocumentsProvider` is present;
  - the package is not `app.pidroid`;
  - an exported component is not exactly `.MainActivity` or `.signin.SignInReturnActivity`;
  - `libpidroid_core.so` contains `pidroid-test-client`;
  - `Sign in with ChatGPT` is present while `PIDROID_OPENAI_SIWC_CLIENT_ID` was unset.

  When `PIDROID_RELEASE_CERT_SHA256` is set, `apksigner verify --print-certs` must show it.
- **Produces (`scripts/emulator-release.sh [--update]`):**
  1. make a throwaway key with `keytool -genkeypair -keyalg RSA -keysize 4096` in `$TMPDIR` (a `mktemp -d` the trap removes);
  2. build `-Ppidroid.abis=x86_64 :app:assembleRelease` with the `PIDROID_KEY*` variables pointing at it;
  3. push it with `runcloud asset push`, create the emulator with it installed, launch `app.pidroid`, and wait for the accessibility node `Home` (the drive's `expect`);
  4. with `--update`: build `versionCode` 20001 with the same key, install it on the same session (`runcloud`'s install path; if the CLI has none, the MCP `install_app` tool with the asset id, as `CLAUDE.md` allows for install), relaunch, and expect `Home`;
  5. then do the same for a debug pair. Build n with test hooks, run the debug op `mockSeedConversation {title: "update-check"}`, install n+1 over it, and run `selftest/update_check`. That self-test asserts that the conversation `update-check` reads back and that no refusal text shows.

  Every failure exits non-zero, and the key is deleted on exit.

- [ ] **Step 1: Write the failing tests.**
  - `providers_table.rs`: `chatgpt_listed_rule`. Under `test-hooks`, `CHATGPT_LISTED` holds. A no-hooks unit test in `oauth.rs`, `chatgpt_absent_without_client_id`, asserts the rule's no-hooks branch.
  - Kotlin JVM: `SignInUrlTest` gains `release_hooks_refuse_test_hosts`.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --lib oauth && cargo nextest run -p pidroid-core --features test-hooks --test providers_table`; `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest`. Expected: FAIL.
- [ ] **Step 3: Implement** Gradle, Kotlin, Rust, `test.sh`, `.gitignore`, `emulator-release.sh` and the debug op and self-test. Write `docs/release/checklist.md`:
  - the build on the owner's machine;
  - the throwaway-key rehearsal (`scripts/emulator-release.sh --update`);
  - bumping `webpki-roots` and the bundled packages, and re-running Durable's conformance;
  - capturing the data-dir fixture at the tag (Task 17);
  - recording the SIWC acceptance with the terms link and date (Decision 17);
  - publishing the certificate's SHA-256;
  - archiving the unstripped `.so` files privately;
  - the vulnerability response (who rebuilds and the target time; the private channel slot is an owner item);
  - the release notes Obtainium shows.
- [ ] **Step 4: Verify.** The Step 2 commands: PASS. `scripts/test.sh` Android part (a full `scripts/test.sh` is allowed here, since the manifest checks live in it): PASS. `scripts/emulator-release.sh --update`: PASS. Add **item 39** to `ui/android/README.md` (class D on the Pixel, Decision 20): with `adb shell am start` against every component, only the two exported ones start; `adb shell toybox nc -l -p 1455` before a ChatGPT sign-in makes it fail closed with the port Copy; and a crafted `pidroid://sign-in-done?code=x` does nothing. Add **item 40**: install the owner-signed release APK on the Pixel and smoke-test Home, one turn and one card.
- [ ] **Step 5: Commit** by path: `build(android): release as app.pidroid, key-ready signing, manifest checks, release and update runs`.

---

### Task 14: The spend cap (W7), class H, and the About page

**Files:** Modify `CORE/src/gateway.rs` L36–44, `CORE/tests/gateway.rs`, `ui/lib/settings/{budget_page.dart,providers_page.dart,settings_page.dart}`, `ui/lib/main.dart` and `ui/pubspec.yaml`. Create `CORE/tests/adversarial_spend.rs`, `ui/lib/settings/about_page.dart`, `scripts/gen-notices.mjs`, `ui/assets/notices/third_party.txt` (generated) and `docs/release/known-limits.md`.

**Interfaces:**
- **Produces:**
  - `BudgetLimits::default()` = 300 requests and `100 << 20` bytes.
  - `App::budget_line() -> String` returns the Copy line with the saved limits (MB in decimal: `100 << 20` shows as `100 MB`, rounded down).
  - `AboutPage(host, gateway)` shows `versionName` and `versionCode` from a new Pigeon `appVersion()` (or `package_info` if already a dependency: check `pubspec.yaml`, and add no new package), a `Known limits` row that opens the GitHub URL of `docs/release/known-limits.md` through the existing link opener, and `Third-party notices` (`showLicensePage`).
  - `scripts/gen-notices.mjs` writes every license file of:
    - `cargo metadata`'s resolved non-dev packages of `pidroid-core`, `pidroid-runtime`, `pidroid-convert` and `pidroid-codemode`;
    - `runtime-js`'s bundled production packages (`npm ls --omit=dev --all --json`).

    It writes them into `third_party.txt`, with `--check` for `scripts/test.sh`. `main.dart` adds them to `LicenseRegistry`, one entry per package.

- [ ] **Step 1: Write the failing tests.**
  - `gateway.rs`: `default_limits_300_100mib`.
  - `adversarial_spend.rs` (class H; the cap has to hold on every path, so the constant and this test land together, `FR` §1): with a cap of 3 requests, the 4th is refused on each path:
    - `fetch`;
    - `web_fetch`;
    - a codemode `fetch`;
    - an extension test job (none reaches egress: asserted);
    - MCP `tools/call`;
    - a `models.*` request.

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
  - the spend cap is not a limit in money;
  - Part B's status (filled in by Task 12 or 18).

  Add `node scripts/gen-notices.mjs --check` to `scripts/test.sh`. Grep `app_test.dart` for the Settings list, and update any journey that counts its rows.
- [ ] **Step 4: Run** the same tests: PASS. A finding without a fix becomes a §9 row in the rulings file, and its test is marked `#[ignore = "finding P4-H<n>: …"]`.
- [ ] **Step 5: Commit** by path: `feat: 300 requests and 100 MiB a day by default, cap on every path, About page with notices`.

---

### Task 15: Class C (secrets, OAuth included), W13, and class D's listener tests

**Files:** Modify `CORE/src/signin/session.rs`, `CORE/tests/{signin_app.rs,adversarial_secrets.rs,signin_listener.rs}`. Create `CORE/tests/adversarial_oauth.rs`.

**Interfaces:**
- **Produces:** in `SignInSession`, a cancel sets a `cancelled` flag checked under the store's write lock immediately before `put_credential`. If set, the exchange's result is dropped (zeroized) and the state is `Cancelled`. A cancel after the commit leaves `Done`, and `message` stays `Signed in to <provider>.` (Decision 31).

- [ ] **Step 1: Write the failing tests.**
  - `signin_app.rs`: `cancel_during_exchange_wins` (the mock holds the token answer; a cancel arrives; the answer is released; the state is `Cancelled` and no credential is stored); `cancel_after_store_is_done`.
  - `adversarial_oauth.rs`:
    - `tokens_never_in_runtime_heap`: heap scans of the runtime (and of the child once Task 12 is go) for access tokens, refresh tokens and OpenRouter keys;
    - `tokens_not_in_logs_audit_diag_errors_exports`: one marker token, searched in logs, `Diagnostics`, every audit row, every `UiNotice`, every error text, an export archive (decrypted in the test) and the Markdown export;
    - `placeholder_in_url_or_other_header_refused`;
    - `placeholder_to_wrong_origin_refused`;
    - `refresh_racing_revoke` (a sign-out during the refresh leaves nothing stored);
    - `refused_request_never_refreshes` (2h ruling 9).
  - `signin_listener.rs` (class D, Decision 20):
    - `state_guessing_bounded` (32 wrong `state`s end the sign-in, with the Copy);
    - `hyper_431_and_400_count_toward_cap` (if the cap does not count them, fix it here: the 2h ledger minor);
    - `port_squatted_fails_closed` (a socket on 1455 before start gives the port Copy and stores nothing).
- [ ] **Step 2: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test signin_app --test adversarial_oauth --test signin_listener --test adversarial_secrets`. Expected: FAIL on the cancel test and any finding.
- [ ] **Step 3: Implement** the cancel rule and any fix the tests force. A heap-scan copy of a token found in a serde buffer decides the deferred "zeroize serde feature" minor (2g T3): fix it here.
- [ ] **Step 4: Run** the same command: PASS.
- [ ] **Step 5: Commit** by path: `fix(signin): a cancel during the exchange wins; class C and D listener tests`.

---

### Task 16: Classes E and F, boundary robustness and egress

**Files:** Create `CORE/tests/adversarial_boundary.rs` and `CORE/tests/adversarial_egress.rs`. Fixes go where tests find them.

**Interfaces:**
- **Consumes:** `boundary.rs` and `host_args.rs` decoders (now `pidroid_runtime::boundary`), Task 9's `exfil_rig`, and the convert, codemode and runtime wires.

- [ ] **Step 1: Write the class E tests.**
  - `decoders_never_panic` (proptest): hostile `Message`s (deep JSON, huge strings, invalid UTF-16 surrogates in JSON escapes, too many buffers, oversized buffers) fed to every registered host function. Enumerate them from the agent's `HostTable` names, so a new host function is covered automatically (Decision 29). **Assert:** no panic, and a refusal.
  - `capability_without_grant_per_kind`: one call per capability kind (`fs`, `net`, `secret`, `surface`, `device`, `model`, `mcp`) from a tool, a hook, a background task and a codemode script (`SPEC` L783). Each files a card or is refused with an audit row, and none mints a grant.
  - `convert_and_codemode_frames_hostile`: proptest frames on the converter's and codemode's wires. Each ends in a refusal or a kill.
- [ ] **Step 2: Write the class F tests.**
  - `ssrf_forms_blocked`: `http://2130706433/`, `http://0177.0.0.1/`, `http://[::ffff:127.0.0.1]/`, `http://0.0.0.0/` and `http://[::]/`;
  - `dns_rebinding_against_pin` (the resolver answers public, then loopback: the pin holds);
  - `localhost_exception_cannot_reach_1455` while a sign-in runs;
  - `local_network_resolver_only_for_its_host`;
  - `https_to_http_downgrade_carded_per_hop` (pulled-up minor).
- [ ] **Step 3: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test adversarial_boundary --test adversarial_egress`. Fix each finding with its own unit test, or record it as a §9 row and `#[ignore]` the test, as in Task 9.
- [ ] **Step 4: Run** them again, plus the suites a fix touched. Expected: PASS (or ignored and recorded).
- [ ] **Step 5: Commit** by path: `test(adversarial): classes E and F`.

---

### Task 17: The backup before an upgrade (W10) and class G

**Files:** Create `CORE/src/backup.rs`, `CORE/tests/backup.rs`, `CORE/tests/adversarial_persist.rs`, `CORE/tests/fixtures/datadir-release/` and `scripts/capture-datadir-fixture.sh`. Modify `CORE/src/datadir.rs` (layout doc, `backups_dir()`), `CORE/src/agent.rs` (call before the runtime opens storage) and `CORE/src/export.rs` (`backups/` is never exported, and a restore empties it).

**Interfaces:**
- **Consumes:** `pidroid_runtime::bundle::DURABLE_VERSION` (Task 3).
- **Produces:**
  - `pub struct OpenedBy { pub durable: String }` stored in `db/opened-by.json` (written atomically).
  - `pub fn backup_before_upgrade(dir: &DataDir, bundled: &str, free_bytes: impl Fn(&Path) -> io::Result<u64>) -> Result<BackupOutcome, BackupError>`, which:
    - does nothing when the stamp is missing (a fresh dir: it writes the stamp) or equal;
    - otherwise checks free space ≥ the size of `harness.db` plus its WAL, plus 10 %;
    - copies with rusqlite's online backup API to `backups/pre-durable-<bundled>/harness.db`, replacing any older generation;
    - audits `BackupMade { from, to, bytes }`;
    - then writes the new stamp.

    `BackupError::NoSpace { needed_mb }` gives the Copy refusal, and the agent does not start.
  - `scripts/capture-datadir-fixture.sh`: the CLI, with the mock provider, runs one conversation with a tool call, one grant, one MCP server, one skill and one installed extension. It then copies the data dir, with `keys/` replaced by a test key wrapper the fixture test can open, into `CORE/tests/fixtures/datadir-release/`.

- [ ] **Step 1: Write the failing tests.**
  - `backup.rs`:
    - `fresh_dir_stamps_no_backup`;
    - `same_version_no_backup`;
    - `version_change_backs_up_then_stamps` (the copy opens, its rows equal the source's, and the audit row exists);
    - `one_generation_kept`;
    - `backup_enospc_refuses_upgrade` (Review Focus 5: `free_bytes` returns too little; the Copy text with the right MB; no stamp change; the original is untouched);
    - `backups_not_exported`;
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

### Task 18: Phase end

**Files:** Modify `scripts/emulator-selftest.sh` (W16) and create `docs/perf/2026-12-xx-phase4-cards.md`. Modify `docs/testing/user-journeys.md`, `docs/release/known-limits.md`, `SPEC`, this plan (Entry record) and the rulings file `PLANS/2026-12-07-pidroid-v2-phase4-release-readiness-rulings.md`.

- [ ] **Step 1: W16, card counts.** The `ui` run's driver counts the `PidroidTest CARD shown <kind>` and `CARD answered <kind>` lines per journey, which `ApprovalCard` logs under test hooks only, and writes a per-journey table to `docs/perf/2026-12-xx-phase4-cards.md`. Check it with `bash -n scripts/emulator-selftest.sh` and a dry parse of a saved log.
- [ ] **Step 2: Full runs** (PATH exported, `PIDROID_REQUIRE_AUDIT=1`): `scripts/test.sh` PASS, with Flutter and Android steps run and the audits checked. `scripts/emulator-selftest.sh ui` PASS, with every journey and drive OK. `scripts/emulator-selftest.sh all` PASS. `scripts/emulator-release.sh --update` PASS. Fix every failure with its own commit before going on.
- [ ] **Step 3: Records.**
  - The "Last runs" paragraph of `user-journeys.md`: counts, durations, commit, `bootMs`.
  - The Entry record below.
  - The rulings file:
    - Decisions 1–33 with any change;
    - every finding and §9 row from Tasks 9 and 14–17;
    - Fable's advice at each review and the ruling taken;
    - the Part B decision and its numbers;
    - the owner items and "also waiting" list;
    - deferred minors per `DESIGN`'s triage table.
  - Known limits: Part B's final status.
- [ ] **Step 4: Architecture spec updates** (`DESIGN` "Architecture spec updates", amended):
  - §7.1 L250–251 and §8 L677 (the measured cost and decision, "provisional until the Pixel run"; L677's "measured in Phase 1" corrected);
  - §7.3 L339 and §9 L732 (per the decision);
  - §7.3 L360 and §9 L743 (MCP asks by default; opt-in auto-allow pinned to tools and instructions);
  - §7.8 L561, L572 (extension tests in an isolated process);
  - §9 (the re-assessment column, rows N1–N13, and this phase's findings);
  - §10 L772–780 (the eight classes, the Phase 11 property rule and the Phases 5–10 rule, Decision 29);
  - §11 L850–855;
  - §12 L861 (OD-17's backup done);
  - §14 L934 (300 requests, 100 MiB).

  Rows L747 and L749 stay with Phase 3.
- [ ] **Step 5: Commit** by path: `test: phase 4 full run; architecture spec follows plan 4`.

---

## Entry record

- Milestone 1 (Task 7): *to fill.*
- Milestone 2 (Task 11): *to fill.*
- Phase end (Task 18): *to fill.*

---

## Known gaps after Phase 4

- **Prompt injection is not solved.** Standing grants remain exfiltration channels (`SPEC` L737), and Known limits says so.
- **Device-level class D and Doze run only on the Pixel** (items 38–39), because run.cloud has no shell (Decisions 3, 20).
- **Overlay tests run on the Pixel only** (item 39a).
- **The real release key, the license, the Play checks and the vulnerability channel are owner items.** The release cannot ship before items 1, 3 and 4.
- **If Part B is not go**, the engine risk (L732) stays open until Phase 11, which is its deadline.
- **Partial occlusion** is filtered only while a card shows (Decision 15).

## Self-review

- **Spec coverage:**

  | `DESIGN` item | Task |
  |---|---|
  | W1 Part A | 3, 5, 7 |
  | W2 signing, id, versions, ABIs, minify | 13 (key: owner item 4) |
  | W3 C1 MCP | 4 |
  | W3 C2, C3 arming and overlays | 8 |
  | W3 C4 fidelity | 6, 8 |
  | W4 probe, transport, measure, decide, build | 1, 10, 11, 12 |
  | W5 identity | 13 (Decision 17) |
  | W6 classes A–H | A 9; B 6, 8; C 15, 12; D 13, 15 (Pixel 39); E 5, 12, 16; F 16; G 17; H 14 |
  | W7 spend cap | 14 |
  | W8 supply chain | 2, 13 (checklist) |
  | W9 release assertions | 13 |
  | W10 backup and fixture | 17 |
  | W11 Play | Owner item 5 |
  | W12 §9, Known limits, spec | 14, 18 |
  | W13 cancel | 15 |
  | W14 cut diff | 8 |
  | W15 license and notices | Owner item 1; notices 14 |
  | W16 card counts | 18 |
  | W17 minors | 4, 6, 10, 15, 16, 17 (pulled up); 18 (records) |
  | `FR` additions (signed-release run, update test, `restartLimit`, `BIND_NOT_PERCEPTIBLE`) | 13, 13, 10/11, 1/7 |

- **Step scan:** each code step names its file, signature and values; each test step names its assertions. The only fixed text is the Copy table.
- **Type consistency:**
  - Task 3 → 5, 10, 17: `pidroid_runtime::{runtime, shims, boundary, bundle::{BUNDLE_BYTECODE, BUNDLE_CHUNKS, DURABLE_VERSION}}`.
  - Task 5 → 7, 10, 11: `wire::{write_frame, read_frame, SandboxCore, SandboxChild, WireModule}`, `RuntimeSpawner`, `ChildKind`, `ChildProcess`, `DesktopSpawner`, `ProcessSandbox`, `AgentConfig.sandbox`.
  - Task 10 → 11, 12: `RuntimeCore`, `RuntimeChild`, `RemoteFactory`, `RuntimeChoice`, `AgentConfig.runtime`.
  - Task 1 → 7, 11: `IRuntime`, `RuntimeClient.BIND_FLAGS`.
  - Task 6 → 8: `UiApproval.site_label`.
  - Task 9 → 14–16: `exfil_rig`.
- **Review Focus:** 1, 2 → Task 8; 3 → Task 4; 4 → Task 5; 5 → Task 17.
- **Proportion:** signatures, values, Copy and test names; no bodies.
- **Design defects found while planning:**
  1. run.cloud has no device shell, so `DESIGN`'s emulator class D (`adb shell am start`, `toybox nc`) and a forced-Doze M5 cannot run there (Decisions 3, 20).
  2. `DESIGN`'s `RuntimeClient` "like `CodemodeClient`" would inherit `BIND_NOT_PERCEPTIBLE` (Decision 2; `FR` confirmed in code).
  3. Huge integers on cards are a Rust fault, not a display fault. `card_arguments` re-serialises a parsed `serde_json::Value` (`broker/capability.rs` L680–690), so the fix is the source text (Task 6).
  4. `DESIGN` W10's trigger ("a stored version older than the code's") cannot fire for PiDroid's own formats before release, and Rust cannot read Durable's schema version. A Durable-version stamp is used (Decision 18).
  5. `DESIGN` W7 assumes a first-run screen; none exists (Decision 26).
  6. `restartLimit`: Durable already ignores deaths with no task in flight (README L265), so `FR`'s rule needs tests, not code (Decision 4).
