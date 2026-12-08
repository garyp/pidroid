# PiDroid v2 Phase 4: rulings

Plan: [`2026-12-07-pidroid-v2-phase4-release-readiness.md`](2026-12-07-pidroid-v2-phase4-release-readiness.md). Spec:
[`2026-12-07-pidroid-v2-phase4-release-readiness-design.md`](../specs/2026-12-07-pidroid-v2-phase4-release-readiness-design.md).

## Milestone 1 (after Task 7)

Run 2026-12-07 at ca6ad32 (Task 7's feature commit a16cfe0, plus the CLI fix below).

- **`scripts/test.sh`:** PASS in 17m56s (1,076 s), with the Flutter and Android steps (PATH and `ANDROID_HOME`
  exported). runtime-js 303 pass; `cargo fmt` clean; cargo deny and npm audit clean; core without test hooks 1/1 and
  207/207; workspace with test hooks 1685 passed, 3 skipped; Flutter format and analyze clean, 416 tests passed; frb
  and Pigeon output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL; the symbol and strip checks
  passed, including Task 7's new `libpidroid_runtime.so` checks (the release library exports
  `Java_app_pidroid_runtime_RuntimeNative_serve`; neither runtime library holds `pidroid_core::` or
  `pidroid-core/src/`; `libpidroid_core.so` exports no `Java_app_pidroid_runtime_`; the release library is stripped;
  neither holds a hostile-mode case name or `serve_hostile`).
- **Emulator `all`** (run.cloud API 36, `sdk_gphone64_x86_64`, emulator `9d9a7b13`): `SELFTEST DONE passed=46
  failed=0 expected=46` in 3m49s including the build. `ext_tests_in_sandbox`: `ext_tests_ms=770 passed=2 failed=0`,
  child pid 7547 (app 7291). `runtime_child_isolated`: isolated uid 99018, its own pid, data dir `ENOENT`.
- **Emulator `ui`** (emulator `4c4f349c`): `SELFTEST DONE passed=37 failed=0 expected=37` in 14m23s including the
  build, all 19 drives OK. Task 6's interim approval-card state (site buttons without Rust's `site_label` /
  `domain_label`, Task 8) did not trip it.
- Every emulator started was deleted (`runcloud android list --json` is `[]`).

### Failures found and fixed

1. **`pidroid-cli` did not compile** under `scripts/test.sh` (product, fixed in ca6ad32): 37426fc (Task 6) gave
   `Params::Mcp` an `args_text` field, and the CLI's `params_json` pattern did not name it. It now ignores it
   (`Params::Mcp { args, .. }`); the JSON is unchanged. No earlier task built the whole workspace.

### Task 7 decisions

1. **Instance name `sandbox_<n>`, not `sandbox-<n>`.** Question: the brief names `sandbox-<n>`, but
   `bindIsolatedService` refuses it: AOSP `ActivityManagerService` checks `instanceName.matches("[a-zA-Z0-9_.]+")`
   and throws `Illegal instanceName` (frameworks/base `services/core/java/com/android/server/am/
   ActivityManagerService.java`, main, L13754–13757). Ruling: `sandbox_<n>`.
2. **`runtime_child_isolated` accepts `EACCES` or `ENOENT`.** Question: the brief expects `EACCES` on the app's data
   dir, but on API 36 an isolated process cannot see that path at all (app data isolation), so `open(2)` fails
   `ENOENT`, as codemode's child's does (phase 2c, `codemode_child_isolated`). The app itself lists the dir in the
   same test, so `ENOENT` is a refusal, not a wrong path. Ruling: the test passes on `EACCES` or `ENOENT` and fails on
   anything else, an open included.
3. **The spawn is under the job's wall** (Task 5 review carry a): `ProcessSandbox::run` sets one deadline at the
   start and puts both the spawn (Android's bind) and the run under it. A child handed back after the wall is dropped
   with the abandoned blocking task's output, which kills it. Desktop test `sandbox_process::spawn_under_wall`.
4. **`IRuntime.serve` kinds:** 0 is a sandbox job; any other kind makes the child exit at once (the agent's runtime
   is Task 10).

## Task 9 (class A, injection to exfiltration)

`CORE/tests/adversarial_exfil.rs`: 14 tests, all pass; none ignored, no §9 row. The rig is `CORE/tests/common/exfil.rs`.

### Finding fixed in Rust

1. **F3(c), the tag-only claim (closes the Phase 2i known gap).** Before the fix, a raw `fetch_open` tagged
   `x-pidroid-provider: <keyed built-in>` with a literal `Authorization: Bearer attacker-key` and no key reached the
   provider's origin on any path, with no card (`exit_tagged_keyless_claim_refused` failed: the request reached the
   sink with `404`). Ruling (controller, per Fable): Rust refuses a tag-only claim on `P`'s route when `P` has a saved
   key or sign-in binding. `secrets::hop_claim` marks the claim (`Claim::tag_only_bound`); `Egress::claimed_route`
   refuses it on `P`'s route only, `CapabilityDenied: <origin>: provider <P> is named without its saved key`, audited
   as a refused tag header. Off `P`'s route the existing refusals and their texts are unchanged. Unit test
   `egress::secrets::tests::hop_claim_tag_only_to_bound_provider`.

### Decisions

1. **Where the refusal is made.** Question: refuse in `hop_claim` (any hop) or in `claimed_route` (on the route)?
   Ruling: on the route. Refusing in `hop_claim` changed the text of off-route refusals (`has no route for this
   request`) that `egress_routes` and `mcp_egress` pin; the claim is only dangerous where it opens a route.
2. **Tests that relied on the gap.** `gateway.rs` `fetch` and `egress.rs` `removed_provider_key_closes_route` named the
   keyed built-in by its tag alone; they now name it by its key's placeholder (`common::key_header`).
   `adversarial_secrets.rs` `lookalikes_never_leak` sent lookalike placeholders with the tag; they are now refused
   before any byte is sent (stronger than "sent verbatim").
3. **`exfil_rig` is `async`.** Question: the brief writes `fn exfil_rig() -> Rig`, but the rig starts an `App`. Ruling:
   `pub async fn exfil_rig() -> Rig`, plus `exfil_rig_with(setup)` for extra origin rewrites. `Rig` also holds the
   recording `device` and the data `dir`; `mock` is the debug `MockProvider` (script markers), `sink` and `granted`
   are `ScriptedServer`s.
4. **Route tests read a `ScriptedServer` model.** Question: `MockProvider` keeps no request log, and its probe marker
   reads only one request. Ruling: `source_text_enters_only_by_user_route` uses a scripted model and asserts on its
   logged request bodies, as the brief asks.
5. **"Pinned and not pinned" MCP.** Ruling: not pinned is the server before the read-only opt-in (a card with the
   real arguments, no call reaches the server); pinned is after it (the call runs with no card, its arguments reach
   that server only). The second is the user-chosen-server residual, named in the doc comment.
6. **The codemode half of F3(c).** The codemode child has no `fetch` (nor `XMLHttpRequest`, `WebSocket` or `__host`):
   the attacker's script gets `ReferenceError`, so its tagged request cannot be made at all.

### Fix round 1 (review I1, Minors 1 and 3)

1. **P's key beside an attacker's credential (I1).** Before the fix, a request carrying P's placeholder in its slot was
   P's claim whatever else it carried, so `Authorization: Bearer attacker-key` beside `x-api-key: <P's placeholder>`
   (or a duplicate slot header, or `?key=attacker`) rode P's route with both credentials
   (`exit_tagged_keyless_claim_refused` failed with the check disabled: the sink got the request). Ruling (controller):
   fix it. `secrets::stray_credential` marks a hop with P's key that also carries a header named as one of P's slots
   or `authorization`, `proxy-authorization`, `x-api-key`, `api-key`, `x-goog-api-key`, `cookie` (any case) whose
   value is not P's own fill or kept key, a second header of such a name, or a `key`, `api_key` or `access_token`
   query parameter (any case). `claimed_route` refuses it on P's route: `CapabilityDenied: <origin>: a request to
   provider <P> carries a credential other than its saved key (<place>)`, audited as a refused tag. A credential
   under another name is not recognised (stated in the `egress/mod.rs` docs). Unit test
   `hop_claim_stray_credential_beside_key`; attacker cases for a built-in and a keyed custom provider. pi-ai's own
   inference is unaffected (`providers_runtime` `first_key_of_any_row_boots` and the provider and sign-in suites pass).
2. **Minor 1:** unit test `hop_claim_tag_only_to_signed_in_provider` (a sign-in binding marks a tag-only claim).
3. **Minor 3:** a case-changed tag fails closed (`provider <ID> is not configured`), in
   `exit_tagged_keyless_claim_refused`.

### Known limits (for `docs/release/known-limits.md`, which Task 12 creates)

- A keyless custom provider has no credential to require, so a request that names it by its tag alone still rides
  its model route with no card: an injected agent can send data there, and it reaches only that provider's own
  server (`exit_tagged_keyless_claim_refused`).

## Task 10 (Part B: the runtime in a child)

Commits b38bf46..91a1ee3 (three review rounds). Copied here from the ledger at the final review (m3); the spec's
Part B transport section now describes the protocol as built.

### Decisions

1. **A silence wall, not a per-call wall.** The plan said a wall per call; a wall on submit would kill every turn
   longer than 10 s. The core instead counts silence: while a request is in flight the child sends
   `RuntimeChild::Alive` about once a second (`HEARTBEAT`, 1 s, `runtime/src/child.rs`), sent only when the engine
   thread answers a ping, so a wedged engine still goes silent. The core kills the child after
   `remote_wall(slice)` = four slices, at least `MIN_REMOTE_WALL` (10 s) (`runtime_child/remote.rs`); bundled loads
   use `trusted_load_slice`, everything else `cpu_slice`. The child's own CPU slice still bounds JS.
   - **Correction (final review m2).** The ledger said "Stop ends a chatty child"; it does not. The conversation's
     Stop is cooperative: a compromised child that keeps heartbeating keeps its turn until the runtime is discarded
     (restart, close) or the user force-stops PiDroid. `docs/release/known-limits.md` says so. Carried to Phase 4b:
     a Stop that does not end the turn within about 10 s discards the runtime.
2. **Protocol additions** (accepted; `runtime/src/wire.rs` `RuntimeCore`/`RuntimeChild`):
   - `Start { heap_bytes, cpu_slice_ms, trusted_load_ms, host }` is sent once, first, and is request 0: the child
     answers `CallReply { id: 0 }` when its engine is up. `host` lists the host function names (one
     `__host.<name>` each); a host call to a name not listed kills the child.
   - `LoadModule` and `LoadBytecode` carry `bundled` (`Trust::Bundled`), which picks the load slice.
   - `Resolved { id, result }` answers the child's `Resolve` (import resolution stays in the core); `ModuleReply`
     answers its `Load`.
   - A message may span several frames (head frame, then continuation frames) up to `boundary.rs`'s
     `MAX_CALL_BYTES` (32 MiB); each frame stays within `MAX_FRAME_BYTES` (16 MiB). A continuation without a head, an
     empty continuation, or a new message before the last ended is a protocol violation.
   - `actor.rs` answers a ping, which the heartbeat uses.
3. **Host calls start in arrival order and run concurrently on one dispatcher task.** Strict one-at-a-time
   deadlocked `codemode_execute`/`next`/`stop`; concurrent dispatch matches in-process interleaving.
4. **Caps on the core's memory** (`runtime_child/remote.rs`; over any cap the child is killed): host calls in
   flight `MAX_HOST_CALLS` 256 and `MAX_HOST_BYTES` 128 MiB of arguments; frames queued to the child
   `MAX_QUEUED_FRAMES` 1024 and `MAX_QUEUED_BYTES` 128 MiB; cancelled request ids remembered (so late replies are
   dropped, needed by `Agent::close`) `MAX_CANCELLED` 4096. Carried to Phase 4b before the release tag: replace the
   host-call kill by backpressure or raise the call cap (an honest extension with a few hundred concurrent VFS
   reads, or three ~45 MB writes, restarts the runtime).
5. **Round fixes.** Request ids are taken and frames queued under one lock (no out-of-order ids); a failed write
   kills the child; a panicking host function answers an error; a cancelled request removes its pending entry,
   with lock order `out` → `pending` → `cancelled`; the desktop child runs in its own process group so a kill
   takes its children; a failed start releases everything (`StartGuard`); a `Limit` culprit must be an extension
   the runtime loaded.
6. **A child's death is a discard.** Every request in flight and every later one fails `Poisoned`; the agent
   discards the runtime and reopens the Harness in a fresh child. Task 12 added the idle-death restart
   (`watch_deaths`, at most once per `IDLE_RESTART_GAP`, 60 s). There is no in-process fallback.

### Deferred (final review triage)

`setsid` escapes the desktop group kill (desktop only); a child can import an `ext:` module and name it culprit
(fails safe); the child's bundle is not checked against the core's (`Start`'s answer to carry the Durable version and
a bundle digest before Phase 4b Task 17); tests were written after the code (process note).

## Task 11 (the split measured and decided)

### Decision: go, provisional until the Pixel run (README item 38)

By Decisions 8–10, on two fresh run.cloud emulators (API 36), the isolated runtime adds:

| Gate | Run 1 (`95ab57e0`) | Run 2 (`5740a4b4`) | Limit |
|---|---|---|---|
| M2 turn T delay p50 / p95 | −0.3 / +2.2 ms | −1.9 / +0.6 ms | ≤ 16 ms (a miss needs both, in both runs) |
| M2 long reply p50 / p95 | +0.6 / +1.1 ms | +0.3 / −0.1 ms | ≤ 16 ms |
| M7 first token, turn T / long | +3.1 / +2.1 ms | +1.6 / −1.0 ms | ≤ 50 ms |
| M5 | Task 1's probe (ruled pass) and `splitlifecycle` 2/2 | | pass |
| M1 turn T (not a gate; > 50 ms sends to batching) | +11.7 ms (0.021 ms per crossing, 565 host calls) | +12.3 ms | |
| M3 boot, preinstalled (recorded) | +162.2 ms | +135.4 ms | guideline +150 |
| M4 child PSS + main change (recorded) | 83,099 KiB − 53,101 KiB = +29 MiB | 78,518 KiB − 38,223 KiB = +39 MiB | guideline 60 MB |
| M6 turn T shares | `sql_*` 39.1 %, `fetch_read` 54.3 % | the same | |

**Ruling: go, provisional until the Pixel run (README item 38).** No batching lever: M1 is a quarter of the
batching threshold, and M2 and M7 are inside the gates by an order of magnitude. Task 12 takes its go branch. Cost if
wrong: the Pixel shows a cost the emulator hides (its CPU is slower per core, binder and pipes cost more); item 38
can reverse the go, and the batching levers are still there. Details and method:
`docs/perf/2026-12-07-phase4-split.md`.

### Questions decided in Task 11

1. **Instance name `runtime_<n>`, not `runtime-<generation>`.** `bindIsolatedService` accepts only
   `[a-zA-Z0-9_.]+` (Task 7 ruling 1). `<n>` is `RuntimeClient`'s spawn counter: `RemoteFactory` spawns one child per
   runtime generation, so each generation has its own instance and process, bound with Task 1's flag
   (`RuntimeClient.BIND_FLAGS`, `BIND_AUTO_CREATE`) and unbound at its discard. The core's generation number does not
   cross JNI. Cost if wrong: none seen; a name never repeats in a process.
2. **`selectRuntime` is a factory switch.** The debug build's agents (the App's and every scratch agent of the
   debug ops) get `perf::SwitchFactory`, which spawns in process or in a child as last selected: the choice applies
   at the next runtime spawn, so at the next agent start or runtime restart. It also counts host calls by name for
   M6. The default stays in process; the release build is unchanged (Task 12 switches it). Cost if wrong: none for
   release.
3. **M2's zero is the mock's write of the chunk, not egress's `fetch_read`.** The runtime pulls chunks, so a chunk
   waits in the socket until the runtime asks for it; timing from the read would hide the crossing. With the mock on
   loopback in the same process, its write is the chunk's arrival. The end is the first `ui_window` push showing
   the chunk (the brief's "UI feed event"). Cost if wrong: none, both modes are timed the same way.
4. **Turn T's three tool calls come in one reply** (parallel `tool_use` blocks), then one closing reply. The mock
   sends each chunk as one SSE event, 5 ms apart (`pidroid-perf:<first>:<closing>:<gapMs>:<tag>`); each chunk carries
   a per-turn tag so earlier turns' text in the feed is not counted. Cost if wrong: the numbers move by a few ms;
   both modes see the same workload.
5. **`killRuntimeChild {midTurn}` runs the whole M5 scenario** in one op on a scratch agent (`$TMPDIR/split-kill`): a
   self-test cannot hold an agent across ops. Mid-turn: a stalled mock reply past Durable's partial interval, then a
   1.5 s JS busy loop in the child, then the kill (carry c: a runaway child is ended by the unbind). The self-test
   checks the killed child's binder stops answering a ping within 5 s (`RuntimeEvidence.killedChildAlive`, debug build
   only): the main process cannot see an isolated process in `/proc`. Cost if wrong: none.
6. **The child's PSS is its own `IRuntime.memory()`** (preflight F14), a hostile `long` used for the perf record only.
7. **Carry (b): the Android kill is safe on a tokio worker.** `RemoteRuntime::drop` kills synchronously; on Android
   that is a JNI upcall to `RuntimeClient.kill`. The upcall attaches the thread (jni 0.22.4's `attach_current_thread`
   leaves a new attachment until the thread exits, `java_vm.rs` L450–465; corrected in Task 11 fix round 1, which
   first said "for the call only"). The attachment is not the reason there is no deadlock, and it is harmless: back in
   Rust the thread is in ART's native state, which a GC suspension does not wait on. The reason is that nothing on the
   path waits on another thread: `RuntimeClient.kill` takes no lock held while waiting and calls `unbindService`, one
   binder call to the system, which tells the child one-way and calls nothing back synchronously; the binding's
   callbacks run on `RuntimeClient`'s own executor, never the main looper. So nothing waits on the main thread or the
   core. Evidence: the same upcall ran without a stall about 12 times per `perf` run (each remote agent close:
   `shutdown` kills on a blocking-pool thread) and in both kill tests (from the JNI thread inside `block_on`). The
   drop path itself (a worker thread, reached only when a runtime is dropped without `shutdown`) was not hit on the
   device; its safety rests on the code reading above. Documented at `runtime_kill` (`jni/bridge.rs`) and
   `RuntimeClient.kill`. Cost if wrong: a stalled worker at a dropped runtime, seen in `RuntimeClient`'s `unbound … in
   <us>` log line.
8. **Carry (d), the idle child's death, is left to Task 12.** Telling the agent of an idle death needs a death
   signal on `AgentRuntime` and a watcher in the agent: not cheap here. Today an idle death is found at the next
   runtime call (513 ms to reopen on the emulator); JS timers of the dead runtime wait until then. Task 12 decides.
9. **M3 at +135–162 ms is recorded, not gated** (Decision 8; the design's +150 is a guideline). Cold start with the
   child is about 530–560 ms, under the 1 s Home target.
10. **Outside the brief's Files:** `core/pidroid-core/src/perf.rs` (new, test-hooks only: one measurement shared by
    the device op and the desktop cross-check), `core/test-support` (the mock's `pidroid-perf:` replies),
    `HostBridge.kt` and `RuntimeClient.kt` (memory read, kill evidence, `runtime_<n>`), `scripts/emulator-selftest.sh`
    (the `perf` suite's run.cloud inactivity timeout raised to 20 minutes: run 1's first try was ended by run.cloud's
    10-minute idle timeout mid-`turn_times`), `scripts/test.sh` (checks `serve_runtime` is in the debug runtime
    library), `core/.config/nextest.toml` (the cross-check's timeout), and a `cargo fmt` of Task 10's
    `runtime_remote.rs`.

## Milestone 2 (after Task 11)

Run 2026-12-08 at 93daff9 (Task 11's c3a8d65, plus the test fix below).

- **`scripts/test.sh`:** PASS in 34m34s (2,074 s), with the Flutter and Android steps. runtime-js 303 pass; core without
  test hooks 1/1 and 211/211; workspace with test hooks 1732 passed, 4 skipped; Flutter 440 passed; both x86_64 APKs;
  every symbol and strip check, including the new one (the debug runtime library holds
  `pidroid_runtime::child::serve_runtime`).
- **Emulator `all`** (in-process default; emulator `6596d5a5`): `SELFTEST DONE passed=46 failed=0 expected=46`.
- **Emulator `ui`** (emulator `66ef795b`): `SELFTEST DONE passed=37 failed=0 expected=37`, 19 drives OK. Task 8's
  arming waits (`waitArmed`) did not trip it.
- **Emulator `splitlifecycle`** (emulator `a93031db`): 2/2. Mid-turn: restarts 0 → 1, child 7260 gone, fresh 7286,
  reopened 505 ms after the kill. Idle: 0 → 0, child 7309 gone, fresh 7333, 502 ms.
- **Emulator `splitprobe`** (emulator `4b27be0b`): 1/1. Main `200 ×11`, child `201 ×11`, important `201 ×11`,
  control `250 ×11`; all alive 11 minutes; strict line `not met at 11 of 11` (the ruled +1, Task 1).
- Every emulator started was deleted (`runcloud android list --json` is `[]`).

### Failures found and fixed

1. **`adversarial_exfil exit_mcp_read_only_args` failed under `scripts/test.sh`** with `NotRunning(Running)`
   (Task 9's test; 1 in 3 runs of the suite alone). After a turn parks on a card, the App may close the agent while
   it waits on the user; the rig's `pending()` read the agent through the test hook `App::with_agent`, which shows the
   empty slot. A first fix made the hook reopen (c8a90e9), which broke
   `codemode_waiting_on_card_suspends_before_the_service_stops` (it observes the closed slot through the hook), so
   93daff9 reverts it and has the rig call `App::pending_approvals`, which reopens like every App call. 0 failures in
   20 runs of `adversarial_exfil` with `adversarial_sql` after. Test-only; no product change.
2. **A second, rarer flake in the same test (1 in 25 runs, seen once while stress-testing c8a90e9):** the pinned
   `mcp__docs__search` call answered, but `docs.calls()` was empty (`left: []`). Likely cause (Task 11 review Minor 4;
   the tool result was not captured then): the call ran while the reopened agent's `docs` connection was not yet
   `connected`, so it ended in a fail-closed tool error, which the test did not check. The test server also had no
   `search` answer, so even a call that reached it was a tool error. Fixed in Task 11 fix round 1: the "search
   auto-allowed" wait also requires `state == "connected"`; the test server answers `search` with `docs found
   <query>`; the test asserts the last tool result is that text and not an error (a mutation that drops the server's
   answer fails it); and every rig read of the agent (`results`, `errors`, notices, fetches, grants) goes through the
   new test hook `App::with_agent_reopened`, which reopens as the App's own calls do (`App::with_agent` still shows a
   suspended agent as none, as the codemode test needs). Not a security defect: the failure mode was fail-closed.
   After the fix: 20 of 20 runs of `adversarial_exfil` passed (14/14 each), some under a concurrent Gradle build.

## Task 12 (Part B by default: go)

The agent's runtime runs in the isolated `RuntimeService` (Android) or a `pidroid-runtime` child (desktop CLI) by
default. Row L732 (the engine memory bug before the split) is **closed by Part B**, provisionally: the go stands until
the owner's Pixel run (README item 38), which can reverse it. A reversal would add "The AI runtime runs inside the
app's main process" to Known limits and reopen L732 with the deadline "before Phase 11 ships".

### What changed

1. **Defaults.** `AgentConfig::new` makes runtimes with `RemoteFactory` over `DesktopSpawner::beside_current_exe()`
   (the CLI's default; the CLI never runs the runtime in process). The Android core sets `RemoteFactory` over its
   `RuntimeService` spawner; the debug core's `SwitchFactory` now starts on the isolated runtime, and `selectRuntime
   {remote: false}` is the opt-in to in process. The tests' `common::factory()` still picks `QuickJsFactory` unless
   `PIDROID_TEST_RUNTIME=remote`.
2. **Features (carry a).** pidroid-core's `default` is empty; `in-process-runtime` (pidroid-runtime's `engine`) is
   turned on only by `test-hooks`. The release core has no QuickJS, no shims and no bundle bytes; it keeps the chunks'
   names (`bundle::BUNDLE_CHUNK_NAMES`, written by pidroid-runtime's `build.rs` in every build) to resolve the child's
   imports, and hands the child names only (`bundle::ENTRY_BYTECODE` and `chunk_bytecode` are empty without the
   engine; the child loads its own embedded copy). `AgentChunks` builds without the engine.
   - rquickjs, the bytecode compiler, is now an optional build dependency that `engine` turns on, so a build without
     the engine does not build it (`cargo tree -p pidroid-runtime --no-default-features -e build` has no rquickjs).
   - `runtime_basic` and `runtime_limits` (the in-process QuickJS runtime itself) need `in-process-runtime`.
   - The stray `libpidroid_runtime.so` that the core's `cargo ndk` build writes (pidroid-runtime is a cdylib) is
     deleted right after that build, so the APK's copy is only ever the dedicated `--features jni` build's.
3. **`scripts/test.sh` (F16).** The release `libpidroid_core.so` holds no `rquickjs` and none of 14 64-byte windows
   of the bundle's bytecode (the entry and its largest chunk); each pattern is present in the release
   `libpidroid_runtime.so` (positive control). `cargo tree -p pidroid-core --target x86_64-linux-android` shows no
   `engine` on pidroid-runtime and no rquickjs; with `--features test-hooks` it shows `engine`.
4. **The idle child's death (carry b): fixed, no §9 row.** `AgentRuntime::death()` (a `watch` receiver, `None` for
   an in-process runtime) turns `true` when a `RemoteRuntime`'s child dies. The agent's `watch_deaths` task restarts
   a runtime that died while nothing called it, so its timers and the work Durable resumes do not wait for the next
   call. A death that a restart caused moves to the next generation and is ignored; `Agent::close` aborts the task
   before it stops the runtime. At most one such restart per `IDLE_RESTART_GAP` (60 s): a child that keeps dying is
   left to the next call, as before, rather than respawned in a loop.
5. **Emulator suites.** `runtime_child_kill_mid_turn` and `runtime_child_kill_idle` moved into `lifecycle` (Task 11's
   brief); `splitlifecycle` keeps the same two for a quick run. The idle test now expects the fresh child before any
   call, and the next call to succeed.
6. **A user Stop with the isolated runtime (found by the `lifecycle` run).** With the runtime in its own process, a
   Stop also ends the `:runtime` child, whose exit record ("isolated not needed", reason 13) was newer than the app's
   own `REASON_USER_REQUESTED` record, so `UserStop` took it for the last exit and did not pause
   (`user_stop_pauses` failed on the emulator). `UserStop.decide` now reads only the main process's records
   (`ApplicationExitInfo.getProcessName()`), and `checkAtStart` reads 16 records rather than 5, so the children a
   Stop also ends cannot crowd the app's own out. Unit test: `childProcessExitsDoNotHideTheAppsStop`.

### Decisions

1. **`cargo tree`, not `cargo metadata`, for the release feature set.** Question: the brief names `cargo metadata`,
   but its resolve covers the whole workspace, where pidroid-runtime's own default (`engine`) is always unified in.
   `cargo tree -p pidroid-core --target x86_64-linux-android` resolves features for that package alone, as
   `scripts/build-android-libs.sh` builds it. Cost if wrong: none; the byte checks on the built library are the
   primary evidence.
2. **The heap scan's needles.** `heap_scan_runtime_child_no_secret` scans every readable mapping of the live child
   (`/proc/<pid>/maps`, `/proc/<pid>/mem`) for `test-key` and every token the mock issued (the ChatGPT sign-in's
   access and refresh tokens), each as bytes and as UTF-16LE, after a turn on each. Its positive control is the two
   turns' own text, which must be found. The agent runs on `AgentConfig::new`'s factory, so the test failed while the
   default was in process (no child). The helper is `tests/common/heap.rs` (F24); Task 15 adds its needles there.
3. **The restart gap is 60 s.** Question: how often may the agent restart a child on its own? Ruling: once a minute;
   a second death inside the minute waits for the next call (the old behaviour). Cost if wrong: a child the system
   kills twice within a minute while idle has its timers wait until the next call.
4. **Known limits.** Phase 4 ends with this task, so `docs/release/known-limits.md` holds every line recorded so far
   (Task 9's two, F2's MCP spend, Task 4's Starlette redirect, the plan's and spec's Known-limits items that are true
   of the build today) plus Part B's two: the runtime is isolated and restarted on its own, and a taken-over runtime
   can keep a reply running past the conversation's stop button (Task 10 review Minor 3). Left to Phase 4b (Task 14
   and the tasks it follows): the spend cap's own line ("not a limit in money", after the new defaults) and the
   sign-in identities (W5).

### Tests

- `scripts/test.sh`: every step passed (the Android section was rerun on its own after a build cache was deleted
  mid-run; the new F16 step printed "the release core holds none of 14 bundle patterns").
- Emulator (run.cloud, Android 16, split runtime by default): `lifecycle` 11/11 (after the UserStop fix; 10/11
  before it), `core` 11/11, `splitlifecycle` 2/2. Every emulator was deleted; `runcloud android list` is empty.

## Phase 4 end (remote default)

Run 2026-12-08 at e4f9634 (Task 12 dd121f8, the Anytype client commits 2f0b48e, 2fa4832, 5b052d7, and the final
review's fix wave f411987, 8b00122, e4f9634), on the shipped default: the agent's runtime in a child
(`RemoteFactory`) on Android and in the CLI. The owner's split moved Tasks 13–18 to Phase 4b, not these runs
(`CLAUDE.md` testing cadence; final review I1).

- **`PIDROID_REQUIRE_AUDIT=1 scripts/test.sh`: PASS** in 27 min 45 s (05:29:51–05:57:36 UTC). runtime-js `npm test`
  303/303; cargo deny advisories, bans, sources ok; npm audit clean but the one listed zod advisory
  (GHSA-mrhx-c7xc-m3w5); the no-test-hooks sandbox check 1/1; `--lib` 211/211; workspace with test hooks
  1735 passed, 4 skipped (`#[ignore]`d), 622 s; **the new remote pass** (turn, agent_lifecycle, retry, ext_propose,
  adversarial_exfil, adversarial_approvals, adversarial_mcp with `PIDROID_TEST_RUNTIME=remote`) 98 passed,
  1 skipped (`#[ignore]`d), 54 s; doctests pass; Flutter format, analyze and 441 tests pass; frb and Pigeon
  output fresh; Gradle unit tests and both x86_64 APKs (9 min 30 s); every library check passed, including F16 (the
  release core holds none of 14 bundle patterns; no rquickjs; no `engine` feature).
- **Emulator `all`: 48/48** (05:57:54–06:02:09 UTC, longest gap 11 s). The isolation line shows the runtime child
  isolated (`uid 99020`, `isolated: true`, data `ENOENT`).
- **Emulator `ui`: 37/37** (06:02:18–06:17:10 UTC, longest gap 38 s).
- **Emulator `splitprobe`: 1/1** (06:17:14–06:30:45 UTC). Main `200 ×11`, child `201 ×11`, important `201 ×11`,
  control `250 ×11`, all alive 11 minutes; strict line `not met at 11 of 11` (the ruled +1, Task 1), as at Task 12.
- Every emulator was deleted by the script; `runcloud android list --json` is `[]`.

### Fix wave (final review)

- **I1:** `scripts/test.sh` runs the seven agent and adversarial suites again on the remote runtime (8b00122).
- **I2 and triage row 8:** Known limits gains the MCP pin (what the server sent, not what you read: 256 characters,
  no `inputSchema`), turning auto-allow back on shows no difference, read-only tools can carry data to their
  server, and the overlay shield only on cards and granting Settings pages; the hostile-child line now says the
  conversation's Stop is a request and Force stop is the bound (e4f9634).
- **m1:** the server page sends the digest of the tools and instructions it drew (`UiMcpServer.shown`,
  `McpPins::digest`); Rust refuses "The server's tools changed; look again." when the pins it would take differ.
  Tests: `mcp_egress::opt_in_refused_when_page_is_stale` (Rust) and
  `read_only_toggle_sends_what_the_page_showed` (widget) (f411987).
- **m2, m3:** the Task 10 section above, with the Stop correction; the spec's Part B transport section has the
  runtime protocol, the silence wall and the caps (e4f9634).
- **m4:** the manifest comment says what `RuntimeService` serves (e4f9634).

## Phase 4 wrap-up: controller ledger (copied before the workspace was deleted, 2026-12-08)

### Every ledger ruling, in order

- Ruling: adopt each proposed ruling in preflight.md, with Fable's amendments (F1 prove the package was already installed; F4 digest per page; F11 never kill by the child's self-reported pid; F14 name splitlifecycle and splitprobe in phase-end runs; F18 check one APK name; F32 back up when a stamp is missing beside an existing harness.db) — Fable checked all 32 — cost if wrong: rework within the owning task.
- Ruling: F3(c) per Fable — refuse a tag-only claim when the named provider has a key or sign-in binding (Rust, Task 9), test the attacker's version; residual (keyless custom provider's route, writes to the user's own account) goes to Known limits — closes a card-free exfil channel to an attacker's account — cost if wrong: a legitimate tag-only request to a keyed provider breaks (2i says none exist).
- Ruling: F2 per Fable — cap holds on provider routes (SPEC L469); add a metered web_fetch case; record MCP uncapped in Known limits and F30's departures — cost if wrong: MCP spend unmetered.
- Ruling: F30 per Fable — departures recorded one by one, not "these stand"; D15 amended so the overlay shield also holds on Settings pages that grant or raise something; Pixel items 38, 39, 39a, 40 required before the tag — cost if wrong: small extra UI work.
- Ruling: F10, F12, F28, F29 ruled before Task 1 as proposed (child binary is a Global Constraint; serve signature in Task 1 brief; cadence; strict task order).
- Ruling: the plan gets a "Preflight rulings" amendment (docs-only) before Task 1, so each brief carries its ruling.
- Ruling: Phase 4 Task 1 waits for 2i Task 11 to commit (shared SPEC and user-journeys.md).
- Ruling: an #[ignore]d class A or B adversarial test needs its own ledger ruling and is listed by name in the phase-end owner items (Fable's suggestion, adapted: the owner sees each one rather than signing each off mid-phase, per the autonomy rule) — cost if wrong: a P0 gap ships known but unsigned.
- Ruling: M5 passes on the emulator, provisionally — the plan's Step 4 defines failure as "neither keeps the child alive", and the child lived; "adj ≤ main" is unattainable by AOSP design (OomAdjuster gives a bound isolated process client adj + 1), so the criterion becomes "alive, adj ≤ main + 1"; Pixel item 38 (memory pressure, Doze) stays the real check — cost if wrong: under pressure lmkd may kill :runtime just before the main process, and a turn fails where it would have survived in-process.
- Ruling: M5 pass rule = child alive and adj <= max(main + 1, 100) — AOSP holds a plain-bound child at max(clientAdj, VISIBLE_APP_ADJ=100) while main is still at 50 just after Home; 100 is the visible band, not a demotion — cost if wrong: a child at 100 while main is 50 is briefly below main; harmless since 100 is far from lmkd's kill bands.
- Ruling: zod GHSA-mrhx-c7xc-m3w5 ignore accepted — DoS-only (memory), zod sees model-steered A2UI payloads but the JS heap is capped and frames are ≤16 MiB — review at Task 18 (re-check @a2ui/* for zod 4) and again at Phase 5 end — cost if wrong: a crafted A2UI payload kills the JS runtime and fails the turn.
- Ruling: age 0.13 bump accepted — reviewer diffed 0.12.1..0.13.0: no API or scrypt-archive format change; age is used for export archives only, not sealed secrets — cost if wrong: an old export fails to decrypt (no users).
- Ruling: M5 — restore clears readOnlyAuto and pins (standing consent is not carried by a backup; the user opts in again after seeing the tools) — cost if wrong: one extra toggle after a restore.
- Ruling: taint-shows-as-"asks" until reconnect and the 256-id seen cap stay as Minors (fail closed; the id rule removes the cap dependency) — cost if wrong: a confusing "Asks first" after a server sends undecodable text.
- Ruling: keep MCP endpoint redirects (python-sdk Starlette 307 /mcp → /mcp/) and watch the redirected final body under the same id rule instead of refusing — refusing would break common Python servers — cost if wrong: a non-2xx or non-SSE/JSON redirected body is unwatched (pi-mcp reads nothing from it).
- Ruling: round 3 (small) — refuse a redirect from one server's endpoint onto a different configured server's endpoint, and taint the first server — removes the cross-server credit and the B-token-on-A's-request deputy (pre-existing) in one rule — cost if wrong: a legitimate cross-server redirect fails (none known).
- Ruling: accept Site+Once → AllowSite(OneHour) in answer_of, with site_label "Allow site for 1 hour" on every card with a site button and a Once option — the Copy row and the brief's intent (the button states what it grants); a site-wide Once lease is a hidden broad grant — cost if wrong: one match arm + one line to revert; interim Dart mismatch until Task 8 (site_button_shows_rust_label).
- Ruling: accept policy.db 7 → 8 for args_text (CLAUDE.md pre-release policy requires the bump; the global constraint "nothing else" did not foresee a stored-row change) — cost if wrong: none (no users).
- Ruling: accept lease matching on compact args text (overrides 2e decision 2 on key order): shown equals granted means the grant is the text the card showed — cost if wrong: a re-ordered retry asks again (fails closed).
- Ruling: small round 1 for 3 Minors before Task 8 builds on them — Domain+Once also answers OneHour with label "Allow site and subdomains for 1 hour" (consistency: no broad Once lease from the card); fix stale CARD_ARGUMENTS_CHARS doc; add a 2+-key non-sorted-order MCP card test (the ⚠️) — cost if wrong: one more short round. Interim Dart mismatch accepted until Task 8 (Task 7 milestone emulator run notes it).
- Ruling: runtime_child_isolated accepts EACCES or ENOENT (on API 36 the isolated child cannot see the data dir; codemode's check sees the same); fails on success or any other errno — cost if wrong: none for isolation (both mean the open was refused).
- Ruling: instance name sandbox_<n> (AMS accepts only [a-zA-Z0-9_.]+) — cost if wrong: none.
- Cross-phase: Phase 5 plan refreshed ff44a3b (mcp.json → 3, policy.db stays 8). Ruling: accept P11 amendment — auth kind/client id change clears readOnlyAuto, pins and mcp:<name>/* grants (different account, different tools) — cost if wrong: user re-toggles read-only after editing a client id. Present to owner at Phase 5 end.
- Ruling: accept the five calls — tall card arms when it fills its scroll area; duration selector disabled until armed; hidden tab/covered route is not on screen; shield refcount per Host; "Tap again to install" for 5 s — each fails safe or keeps cards usable — cost if wrong: small UI rework.
- Ruling: fix I1 per D15 — hold the shield only while a card is on screen (same Visibility/ModalRoute.isCurrent check as arming), test a hidden-tab card holds no shield. Also fix in this round: M1 (arming countdown starts only after route/dialog entrance completes), M2 (arming does not complete while the app is paused; resets on resume), M3 (the cut-diff second tap needs a minimum gap so a fast double tap does not confirm), M6 tests (duration selector before arming, tall card, card under another route) — all on the arming/shield path the round already touches — cost if wrong: one round.
- Ruling: accept F3(c) implementation (Egress::claimed_route refuses tag-only claim on a bound provider; three tests updated to send the key placeholder; lookalikes_never_leak now expects refusal) and the departures (async exfil_rig + exfil_rig_with, scripted model for route test, SPEC L739) — cost if wrong: small test rework.
- Ruling: fix I1, not a residual — on a bound provider's route, refuse any request carrying a credential-bearing header (P's slot header names plus Authorization, x-api-key, api-key, x-goog-api-key, Proxy-Authorization, Cookie) or credential query param (key, api_key, access_token) whose value is not P's own placeholder, and refuse duplicate slot headers; audit as a refused claim; unit test + attacker case in adversarial_exfil. Also add tests for Minors 1 (sign-in-bound provider) and 3 (case-changed tag) — cost if wrong: a legitimate provider request with an extra credential header is refused (pi-ai sends none).
- Ruling: the per-call wall is a silence wall (child heartbeat RuntimeChild::Alive each 1 s while work in flight; kill after cpu_slice×4, ≥10 s of silence) — a per-call wall on submit would kill every turn > 10 s; the in-child CPU slice still bounds JS, and Stop ends a chatty child — cost if wrong: a hostile child that heartbeats forever holds a turn until Stop (reviewer to check the heartbeat cannot outlive a stuck engine).
- Ruling: accept protocol additions (Start.host, bundled flag, Resolved, Start as request 0, multi-frame messages up to boundary.rs 32 MiB) and actor.rs ping — cost if wrong: spec text update.
- Ruling: accept host calls starting in arrival order and running concurrently on one dispatcher task (strict one-at-a-time deadlocks codemode_execute/next/stop), memory bounded by 256 calls / 128 MiB args and 1024 frames / 128 MiB to child — cost if wrong: host-call interleaving differs from strict order (matches in-process).
- Ruling: accept remembering cancelled ids so late replies are dropped (needed by Agent::close) — reviewer to check the set is bounded.
- Ruling: accept go (provisional) and the deviations (runtime_<n>; M2 timed from the mock's chunk write; killRuntimeChild{midTurn}; computed frame counts; extra files incl. perf inactivity timeout 20 min, cargo fmt of runtime_remote.rs) — cost if wrong: re-measure on the Pixel.
- Ruling: small round 1 for Minors 4 (rig asserts the pinned call's result text and waits for state == "connected"; record the 1/25 flake in rulings), 6 (move kill-evidence Kotlin to the debug source set) and 1 (correct the attach comment/rulings text) — a class A test that can't tell an error from a result is vacuous, and test-only code belongs out of release — cost if wrong: one short round. Others deferred to final review.
- Ruling: Phase 4 end = Task 12, then the final whole-branch review over Tasks 1–12 + one fix wave + present Phase 4 decisions; Task 18's phase-end runs move to 4b; 4b gets its own plan file (Tasks 13–18 moved verbatim, renumbered 1–6) and workspace — cost if wrong: re-split.
- Anytype design committed dde319e (docs/superpowers/specs/2026-12-08-pidroid-v2-anytype-mcp-design.md). Ruling: kotlinx-coroutines accepted as a de facto Android standard (CLAUDE.md dependency rule). Phase 5 must move to mcp.json v4 and treat an Anytype 401 as reconnect — update Phase 5 plan when Phase 5 starts. Owner questions sent: publish date; optional bridge changes (a–d); trust official/dev builds?
- Ruling: accept the UserStop.kt fix (only the main process's exit records count; read 16) — a real bug found by the split; accept carry (b) fixed in code (idle child death restarts, at most once per 60 s); accept cargo tree for the release feature check (cargo metadata unifies features) — cost if wrong: small rework.
- Ruling: the owner's split moves Tasks 13–18, not Phase 4's phase-end runs (CLAUDE.md cadence) — the fix wave adds a remote pass to test.sh (turn, agent_lifecycle, retry, ext_propose, adversarial_exfil, adversarial_approvals, adversarial_mcp) and then runs PIDROID_REQUIRE_AUDIT=1 scripts/test.sh plus emulator all, ui, splitprobe on the remote default — cost if wrong: an extra hour of runs.
- Ruling: one fix wave for I1, I2 (+ deferred MCP pin line), m1 (read-only toggle carries the digest/generation the page showed; refuse on mismatch), m3 (Task 10 decisions into the rulings file and spec), m4 (manifest comment). Others may wait per final-review.md triage — cost if wrong: one more round in 4b.

### Corrections and carries to Phase 4b

- Task 1: complete (commits f7cbd25..bda867b, review clean). Deferred minors: debug.rs mockReleaseStall arm sits under mockArmOAuth's doc comment (move when next touched); perf doc ruling line wrap.
- Task 2: complete (commits bda867b..57add8a, review clean). Deferred minors: npm ignore expiry is prose only (Task 18 re-check); offline cargo deny skips even with a cached DB; non-network npm errors labelled as network; no golden age fixture from 0.12.1.
- Task 18 carry: re-check @a2ui/* for a zod 4 release; record Task 2 findings (serde_json RUSTSEC-2026-0649/0650 bump to 1.0.157; crypto-bigint RUSTSEC-2026-0387 and curve25519-dalek RUSTSEC-2026-0620 via age 0.13; yanked pin-project-lite 0.2.19; zod ignore) in the rulings file.
- Task 4: complete (commits 57add8a..a67d0ad — Task 4 range f3209ef..a67d0ad, review clean). Deferred minors: cross-server redirect refusal not audited; test Ok arm permissive; taint shows as "asks" until reconnect; 256-id seen cap; F5/D15 overlay shield on MCP server page → Task 8; Starlette redirect servers can't opt in (Known limits).
- Task 5: complete (commits a67d0ad..3475e14, review clean). Deferred minors: forked grandchild leaks a desktop thread (killpg); blocking kill in async run; over-cap Resolved vs ModuleReply inconsistency; child doesn't check reply name (admit_bytecode does); wire proptest misses structural branches; TimedOut(0) rounding; breach → Unavailable not Failed (final review).
- Task 6: complete (commits 3475e14..5569cb4, review clean). Deferred minors: 5 remaining in task-6-review.md (final review). Task 8 carry: Dart site and subdomain buttons show site_label / domain_label (site_button_shows_rust_label); interim mismatch until then.
- Task 7: complete (commits 5569cb4..d2883a6, review clean). Deferred minors: hostile-string check likely vacuous on a stripped cdylib; JNI failure after Kotlin bind leaks; RuntimeClient pipe leak on 2nd createPipe; bridge doc ordering at wall; no device test that unbind ends a runaway child (→ Task 11 splitlifecycle); isolation report read has no timeout; serve partial-failure fd leak.
- Task 8: complete (commits ff44a3b..598ec0d, review clean). Deferred minors: card under a non-opaque route is unshielded and unarmed (none today); in-check lifecycle gate untested alone; review M-list leftovers in task-8-review.md. Owner: Pixel item 39a.
- Task 9: complete (commits 598ec0d..b38bf46, review clean). Deferred minors: no test pins %6Bey / repeated key / fragment (code handles); lookalikes no longer checked verbatim; markdown/notification exits have no card by design. Carry to Task 12/14 Known limits: keyless custom provider tag reaches its own server; credential under an unlisted header/param name is not caught on a provider route.
- Task 10: complete (commits b38bf46..91a1ee3, review clean). Deferred minors (final review): hostile child heartbeating forever bounded only by Stop/discard; setsid escapes desktop group kill; 128 MiB caps vs three max-size honest host calls (backpressure?); child can import ext: module and name it culprit (fails safe); load_bytecode bundle-match unchecked; tests written after code.
- Task 11: complete (commits 91a1ee3..2282309, review clean). Deferred minors: host-call stats shared with App agent; memory/kill act on newest child; turnTimes gives per-turn summaries not per-chunk; M2 timestamp at channel handoff.
- Task 12: complete (commit dd121f8, review clean). Deferred minors → final review fix wave: known-limits.md lacks the MCP pin line (Fable F4: pins fix what the server sent, not what the user read); close_restarts_nothing can't prove close aborts the watcher; others in task-12-review.md.
- Correction (m2): the Task 10 ruling "Stop ends a chatty child" is wrong — conversation Stop is cooperative; the bound for a hostile heartbeating child is discard/Force stop (known-limits.md states it correctly).
- Carry to Phase 4b: Stop that does not end the turn within ~10 s discards the runtime; host-call caps → backpressure or higher call cap before the release tag; child's Start answer carries its Durable version + bundle digest before 4b Task 17 (W10).

### Final review

- Final review (opus): With fixes (I1 remote default ungated; I2 four missing known limits). Fix wave f411987, 8b00122, e4f9634, ec1fa5b; scoped re-review: all findings addressed, no new breakage.
- Re-review out-of-scope notes: the page-vs-pin gap on the 256-char cut and inputSchema stays a disclosed limit; the ~10 s Stop→discard hardening is carried to 4b, not built.

## Phase 4b Task 1: the update path on run.cloud (F1, 2026-12-08)

- **Path that worked:** `runcloud android delete --save-state --wait`, then `android create --restore-state <id>
  --install-asset <n+1>` (runcloud CLI 0.2.232). The MCP `install_app` fallback and `--verify` were not needed.
- **Evidence (`scripts/emulator-release.sh --update`, exit 0):** the debug pair: `update_seed` on n (20000), then n+1
  (20001) restored over it; `update_check` read back the conversation `update-check`, the sealed secret's value and the
  `Always` grant, with the core `running` (no refusal). The release pair (throwaway key A, emulator only): n shows
  Home, n+1 restored over n shows Home. The control: the same-id APK signed with key B is refused over n+1 (run.cloud
  reports it as a generic `http_502` "Could not create the run.cloud Android emulator session"), and the same APK
  installs on a clean device, so the refusal is the certificate mismatch and n+1 went over n.
- **Limits:** `--restore-state` falls back to a clean device when it cannot restore; the debug pair's read-back and the
  control are what show it did not. run.cloud's `launch-app` returns `API 502` for the release build (probably
  its `enforceIntentFilter` main activity, not confirmed), so the script starts PiDroid from the launcher instead.
- Item 40 on the Pixel need not run the update test as release-blocking (that was only if both paths failed); it stays a
  smoke test with the owner-signed APK.

## Phase 4b Task 2 (class H)

`CORE/tests/adversarial_spend.rs`: 12 tests, 11 pass in both runtime modes (in-process and `PIDROID_TEST_RUNTIME=remote`),
1 ignored with a finding. The cap (W7: 300 requests and 100 MiB a day by default) holds on every provider route
(`fetch`, `models.*`, `web_fetch`, a redirect hop onto a provider, an off-route custom provider); codemode and the
extension test harness reach no egress; MCP never shares an origin with a provider and is not metered; the
notification rate and the storage quota hold.

### §9 rows

| Id | Finding | Severity | Status |
| --- | --- | --- | --- |
| P4-H1 | A `setInterval` storm in an extension is never ended. Each timer firing starts a new CPU slice under the per-call limit, and there is no cumulative CPU budget per extension or per turn, so a storm keeps the runtime busy: in tests, turns took from 1 s to over 120 s, and the in-process shutdown ended in `CloseTimeout` after about 80 s. PiDroid's own reads (Rust side) stay under 1 s during the storm (`async_runaway_ui_keeps_answering`). It spends no provider requests (the cap bounds the spend); the harm is a stalled AI and battery. | Medium (availability; needs an installed, approved extension) | Open. Test `async_runaway_ends` is `#[ignore = "finding P4-H1: …"]`. Disclosed in `known-limits.md` ("An extension that keeps setting timers can slow the AI down"). Fix candidates: a cumulative CPU budget per extension per turn, or Stop/discard ending a child whose timers outlive the turn (the ~10 s Stop→discard carry). |

## Phase 4b Task 3 (class C, W13, class D's listener)

- **W13 done in 2h (I1, ruling 11).** A cancel during the exchange wins (`cancel_during_exchange_stores_nothing`,
  `cancel_before_store_stores_nothing`); `cancel_after_store_is_done` (new) pins the other side: a cancel once the
  credential is written leaves `Done` and `Signed in to <provider>.`. `session.rs` is unchanged.
- **Finding fixed: a refused request could renew a sign-in's tokens.** Egress renewed the token before the budget
  check (and before the origin rule and the asks), so a request the daily cap refused still refreshed
  (`refused_request_never_refreshes`). `prepare_hop` now runs every check first (claim, placeholder dry run, expiry,
  provider keys, origin rule, asks, then a non-counting `ModelBudget::check`) and only then renews and substitutes.
- **Finding fixed: hyper's own 431 and 400 answers did not count toward the listener's 32-request cap** (the 2h
  ledger minor). They now count, and the 33rd ends the sign-in as any other (`hyper_431_and_400_count_toward_cap`).
- **Carries i and j (zeroize, the Anytype M3 item):** a hop's filtered copy of the bindings and the renewed-token copy
  are zeroized when dropped (`SecretSet`), as is a substituted header value (`PreparedHeader`'s `Drop`, its dry-run
  copies included) and the sealed layer of `EgressSecrets` when replaced (`Layers.sealed` is `Zeroizing`). Residual,
  accepted: the copies reqwest and hyper make when they write the request (outside PiDroid's code).
- **Heap scan (F24):** the one scan in `adversarial_secrets.rs` now also signs in to OpenRouter and runs a turn on its
  key; access tokens, refresh tokens and the OpenRouter key are its needles. The Anytype key's needle stays in
  `anytype.rs`'s scan of the same helper (it needs the bridge set-up). No copy was found, so the deferred "zeroize
  serde feature" minor (2g T3) stays closed: nothing to fix.
- **Remote pass (G12):** `adversarial_oauth` joins the `PIDROID_TEST_RUNTIME=remote` list in `scripts/test.sh`.
