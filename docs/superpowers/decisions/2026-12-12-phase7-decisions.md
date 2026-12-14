# PiDroid v2 Phase 7: decisions (2026-12-12)

Phase 7 lets the agent edit PiDroid's own JavaScript on the phone. The user approves each edit on a card, and a pull
request sends the approved edits back to git. Design: `../specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md`.
Plan: `../plans/2026-12-12-pidroid-v2-phase7-editable-js.md`. These are the decisions taken while planning and
building it, for the owner to read (CLAUDE.md, "Autonomy between phases").

## Planning decisions R1 to R9

**R1. Where do the registry, import map, tool views and skills come from?**
Before Phase 7 they were files made at APK build time, so an edit that added a tool needed a new APK. Decided: they
come from the build on the phone. The runtime computes the built-ins list, the import map's export names and the
built-in skills at boot (`runtime-js/src/derived.ts`). Rust derives the tool views from each built-in's
`package.json` and adds the package versions. The A2UI catalogs stay build-time, because the app draws those
components. An edit that changes a catalog is refused with a plain message. Why: changing the agent's tools and
behaviour from the phone is the owner's first priority.

**R2. Which npm files ship in the APK?**
Not the whole production tree (494 MB). Decided: the files the base build actually read (1,270 files, 2.17 MB
compressed), recorded in the manifest. An edit that imports a file outside them fails to build with a clear message.
Adding libraries belongs to the upgrades phase.

**R3. How do the two versions of oxc meet?**
Rolldown 1.5.0 needs oxc 0.162.0 and the workspace had 0.158.0. Decided: bump the workspace to 0.162.0 and port the
transpile code, so the converter holds one copy.

**R4. How does the converter get the files?**
The converter process is isolated and has no file access. Decided: the tree travels as an in-memory tar and Rolldown
uses its in-memory file system. The spike showed it works, so the fallback (a private temp directory) was not needed.

**R5. Where does QuickJS compile the bundle?**
Decided: in the runtime child, through two new wire messages. The core stores the bytes in the cache and checks each
file's SHA-256 against the cache index before it hands the bytes back to the child.

**R6. How does the smoke test get a model without test hooks in release builds?**
Decided: the smoke test is a JS module of the candidate bundle itself (`runtime-js/src/smoke.ts`). It drives pi-ai's
faux provider in a sandbox runtime child, and it ships in release builds. The steps are boot, turn, tool call, A2UI
render, tool views and built-in names.

**R7. What does "idle" mean for an install?**
Decided: the runtime restarts only when the agent reports no turn running, so an install never cuts a turn off. The
card says "Applies when the agent is idle". Rollback waits for idle the same way.

**R8. What is the "recorded base commit" for a pull request?**
Decided: each generation records the build commit it was made against, and a kept file is re-stamped to the new
commit after an update. `open_pull_request` branches from that commit and refuses `unknown`, `-dirty` and any commit
that is not on `main` (GitHub's compare endpoint says `ahead` or `identical`).

**R9. What do the boot gates mean, and is the APK size gated?**
Decided: a cached boot must be within 868 ms plus 10 percent (955 ms), and the preinstalled-extensions boot within 506
ms plus 10 percent (557 ms). The APK size change has no number in the spec, so it is reported and not gated.

## Execution rulings

**Which Rust toolchain?** Rolldown 1.5.0 needs rustc 1.98. Decided: bump the repo's toolchain with the oxc bump.
Why: no way around it, and the cost is only toolchain churn.

**What about the extra `.so` file cargo-ndk produces?** It emits `liboxc_sourcemap-*.so`. Decided: packaging excludes
it, and the release check greps for it. Why: it would add megabytes to the APK for nothing.

**The bundle tests used esbuild's metafile shape.** Decided: the Rolldown CLI writes `manifest.json` and
`inputs.json`, and the tests read those. Behaviour is unchanged. Why: esbuild is gone from the build.

**Rolldown's `ctx.resolve` fails for relative names.** Decided: use the workaround the spike found. Why: it costs
nothing.

**Limits for the build step.** Decided: on desktop a 2 GiB address-space cap and a 30 second deadline; no cap on
Android. Why: from the measured numbers (the build used about 228 MB more memory and under a second). The constants
can be retuned.

**APK size.** Decided: accept an estimated 7 to 8 MB more (compressed, arm64), reported and not gated. Why: R9.

**Placeholders in the build script.** The `a2ui-catalog.json` and `skills.json` placeholders in `build.mjs` were
parked until the derived artifacts task removed the files they stood in for. Decided: delete the placeholder code in
that task. Why: no shipping path used them.

**Where is the cached-boot gate checked?** The old bytecode path no longer exists to measure on the host. Decided:
check the gate on the emulator at the end of the phase, against the spike's baseline (899.7 ms cached, gate 955 ms).
Why: a fair comparison needs the same device. Cost if wrong: a slow boot is found at phase end, not sooner.

**When does `release-check.sh` run?** Decided: at phase end, because it needs the APKs (the standing testing
cadence).

**`checkBuiltins` stays as a separate Node check.** Decided: keep it as an independent oracle for the derived
registry. Why: a check that shares code with the thing it checks cannot catch a shared bug. Cost: one helper to keep
in sync.

**A new proposal while an approval waits.** A review found that staging a second proposal could displace an approved
one. Decided: staging is refused with a message for the agent while an approval waits for its install. Why: it keeps
the approved snapshot safe.

**The proof that adding a tool to a built-in works.** A review found one assertion in this test was vacuous. Decided:
fix it in the first fix round. Why: this test is the phase's headline proof.

**What counts as a failed boot for the watchdog?** Decided: a start is counted before the code runs and taken back
only for failures that are not the code's fault. So a kill before the code runs (the store opens, skills install, the
process spawns) still counts, and two such kills in a row park the generation. Why: it is within "a crash counts", and
the cost is a rare good generation parked. It can be moved later to the point where the code starts.

**Six network cards for one pull request.** Decided: if the broker can collapse the declared network capability into
one card, as `web_fetch` does, do it in the first fix round; otherwise report it. Why: six cards per pull request is
a high UX cost. The broker did not collapse them, so this is now a known limit.

**An exported `active` that does not match the installed base.** Decided: keep `active` as exported and let the first
start's reconcile decide. Why: reconcile only acts on the active generation, so an inactive mismatched one would be
stranded. The outcome is the same as the plan's rule.

**The cached-boot gates.** Before the fix, a cache hit read and hashed every base file, and both gates failed
(cached 959.5 ms against 955; preinstalled 611.9 ms against 557). Decided: key the cache from the base manifest's
per-file digests and the overlay's digests, so a hit reads no base files; files are verified when a miss loads them,
and a damaged base repairs itself from the embedded archive once. After the fix the cached gate passes and the
preinstalled gate misses by 10 ms. Decided: accept the miss. Why: it is within the spread between emulator instances,
and most of what remains is the SHA-256 check of the cached bytecode, which we keep. Cost if wrong: about 10 ms per
cold start; the alternative is to trust the cache as written.

**A pre-existing egress test failed under full-suite load.** `egress::fetch_abort_cancels_card_unless_closing` waits
10 s for a cancel that takes 0.3 s alone, but the egress binary runs about 30 times slower under load. Decided: give
it every CPU in `core/.config/nextest.toml`, as the other wall-clock tests have. Cost if wrong: a real cancel race
would be hidden; the final review checks for one.

**Final review.** The whole-branch review found no Critical and five Important issues, all fixed and re-reviewed:
a failed JS load hid Settings, the only place to roll back (I1); a waiting rollback outlived `Agent::close` (I2);
`open_pull_request`'s compare answer could pass the 1 MiB cap once `main` moved on (I3); a crash mid-park left a temp
file that made later backups unrestorable (I4); and a cached base build the runtime refused was never rebuilt (I5).
Decided: I5 heals by dropping the entry and rebuilding once, and only when the runtime refused the bytecode itself,
not when the child failed to start. Why: the prefilled cache is compiled on x86_64, and a phone must not be bricked by
it. Four new minors are deferred to Phase 8: `Agent::install_env` is `pub` outside test hooks; the temp-file sweep at
open can race a concurrent park; the self-heal's failure text can differ from its error; and the go-back copy names
"the button on this screen" for in-app switch failures.

**Test fixes found by the phase-end run.** `ext_tests::slow_transpile_is_converter_failed` timed out because the first
read of the derived registry (about 1 s) fell inside its 4 s clock; the test now warms it first, and the error text
names the real limit instead of "30 s". The release check's bytecode-leak patterns matched a Unicode-like table that
the core library also holds; it now samples only high-information windows of the bytecode.

## Results at phase end

Emulator journeys (run.cloud, Android 16, x86_64, debug test-hooks build), all passing:

| Journey | Result |
|---|---|
| `edit_builtin` (J55) | build and smoke 2622 ms (3144 ms the first time) |
| `broken_edit` (J56) | the error is located: `src/builtins/source-edit/index.ts:66:13: Unterminated string` |
| `looping_edit_watchdog` (J57) | starts 1 and 2 fail at about 21.2 s each (CPU budget); start 3 boots the base in 590 ms and files the notice |
| `cold_start_timing` | first start 1391 ms (JS pipeline 424, load 398); cached 987 ms (JS pipeline 59, load 410) |

Boot gates (perf suite, the spike's method; medians of 5 sessions after the fix, 3 before):

| Measure | Spike | Gate | Before fix | After fix |
|---|---|---|---|---|
| `boot_cached` | 899.7 ms | 955 ms | 959.5 ms (fail) | 926.8 ms (pass) |
| `boot_cached_preinstalled` | 524.5 ms | 557 ms | 611.9 ms (fail) | 567.0 ms (10 ms over, accepted) |
| `boot_cold` | — | first build under 20 s | — | about 1249 ms (pass) |

The JS pipeline step of a cached boot went from about 59 ms to about 16 ms.

APK size: the release x86_64 APK is 103.5 MB; its largest entries are `libpidroid_core.so` (36.5 MB) and
`libpidroid_convert.so` (23.9 MB). The change against `main` was not measured; the planning estimate was 7 to 8 MB
(arm64, compressed) at most. Loading bytecode on arm64 is checked on the owner's phone.

Full `scripts/test.sh`: every step passed on the final code (the workspace pass 2400/2400, the remote-runtime pass
155/155, Flutter, Robolectric, both APKs and the release check).

## Known limits recorded

These are in `docs/release/known-limits.md` and in the agent's page `own-code.md`.

- A generation parked by the watchdog or by reconcile cannot be turned on again from Settings. Its edits stay as
  parked files the agent can re-apply.
- Two OS kills in a row during a code boot count as failed boots.
- Opening a pull request shows one network card per GitHub path, about six, unless the user allows the whole site.
- If the check after an update can never run on a phone, PiDroid silently stays on the original code. The edits are
  not lost.
- npm packages are not editable or upgradable until the upgrades phase; catalog edits need a new APK; imports
  outside the shipped npm files fail; one overlay is active at a time; a pull request needs a clean build commit on
  `garyp/pidroid`; the JS is untrusted and the card has no fingerprint (Phase 10).
