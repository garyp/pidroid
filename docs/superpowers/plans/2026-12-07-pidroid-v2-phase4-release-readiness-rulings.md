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
| P4-H1 | A `setInterval` storm in an extension is never ended. Each timer firing starts a new CPU slice under the per-call limit, and there is no cumulative CPU budget per extension or per turn, so a storm keeps the runtime busy: in tests, turns took from 1 s to over 120 s, the agent's start-up took from seconds to over 120 s (found at the phase end, Task 6), and the in-process shutdown ended in `CloseTimeout` after about 80 s. PiDroid's own reads (Rust side) stay under 1 s during the storm (`async_runaway_ui_answers_while_start_stalls`, `async_runaway_ui_answers_while_a_turn_waits`). It spends no provider requests (the cap bounds the spend); the harm is a stalled AI and battery. | Medium (availability; needs an installed, approved extension) | Open. Test `async_runaway_ends` is `#[ignore = "finding P4-H1: …"]`. Disclosed in `known-limits.md` ("An extension that keeps setting timers can slow the AI down"). Fix candidates: a cumulative CPU budget per extension per turn, or Stop/discard ending a child whose timers outlive the turn (the ~10 s Stop→discard carry). |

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

## Phase 4b Task 4 (classes E and F, carries a and b, the Stop button)

`CORE/tests/adversarial_boundary.rs` (class E) and `adversarial_egress.rs` (class F), both in the remote pass (G12).
None ignored.

- **Finding fixed (class F): a granted `net:` hop could reach PiDroid's own sign-in listener** (any spelling of
  `localhost:<port>` while a sign-in ran). Each request counted toward the listener's 32-request cap, so an extension
  could end the user's sign-in. Egress now refuses any spelling of an open listener's socket first, before every other
  check (`sign_in_gate`; `CapabilityDenied` with "This address is PiDroid's own sign-in page while a sign-in runs; only
  your browser may open it", no card, audited). Tests `localhost_exception_cannot_reach_1455`,
  `egress::sign_in_listener_unreachable`, `open_ports_lists_listener_until_closed` (8cdfa83).
- **Accepted residual (G23):** a local-network MCP server whose name resolves to loopback can reach Anytype's socket
  without the key (`local_network_server_reaches_anytype_socket_without_key`); in Known limits ("Anytype"). The same
  residual reaches the sign-in listener's port only to end a sign-in early (Task 4 minor M2; can wait).
- **Carry a (G1) built:** Stop discards a runtime child that has not ended the turn within 10 s (`STOP_GRACE`), and
  the discarded turn does not replay (`stop_discard_does_not_replay`; `Conversation.abort` in the fresh runtime).
  Ruling (controller): wire a **Stop button** in the composer (Send becomes Stop while a turn runs; "Stopped." for the
  cooperative abort), since G1 assumed a UI Stop existed (3f9dc4c, 3ef8e67, c18e2a5).
- **Carry b (G7) built as backpressure:** the core stops reading the child's pipe while 256 host calls or 128 MiB of
  arguments are in flight, instead of killing it. Ruling: holding (not killing) a child whose host calls never finish
  is accepted; memory stays bounded and Stop or shutdown ends it.
- §9: no new row.

## Phase 4b Task 5 (W10 backup, class G, the format freeze)

`CORE/tests/backup.rs` (15 tests; `capture_release_fixture` ignored, run by `scripts/capture-datadir-fixture.sh`) and
`adversarial_persist.rs` (3 tests), both in the remote pass. No finding; no §9 row.

- **W10 built for `harness.db`:** the stamp `db/opened-by.json`; a copy to `backups/pre-durable-<version>/` before a
  newer Durable opens the database (one generation), audited `BackupMade`; refusals for a newer stamp and for too little
  space (the Copy line); Settings → Backup's "Restore the copy from before the update" (R3), reworded per review I2.
  The runtime child answers `Start` with `{durable, bundle_sha256}`, checked for equality (G8).
- **G8 departure (accepted):** `runtime_cannot_change_core_state` compares `policy.db`'s state tables (grants,
  settings, extensions), not the raw file, since every refusal writes an audit row.
- **F32 departure:** an older export, once restored, is stamped with its own Durable and marked, so it migrates with no
  copy (the archive is the copy); in Known limits.
- **Format inventory (G19)** in `datadir.rs` and `format_versions_pinned` against the `datadir-2.0.0` fixture (G22).
- **G20:** every "delete the data directory" refusal now says "clear PiDroid's storage (Android Settings → Apps →
  PiDroid → Storage & cache → Clear storage)" (Task 5, the fix wave's final Minor 1).
- **Fix wave (final review):** the free-space check now runs after stale `.partial-*` copies are removed (Important 1,
  `backup_ignores_stale_partial`); leftover `.harness-restore-*` directories are removed and not exported; composer
  Stop tries every running turn; the Backup page reports a failed restart; a failed Stop resets the "Stopped." flag;
  the Known-limits timer line stands alone (6f2caa8, fed1a5a, ce7297f; re-review 7/7 addressed).

## Phase 4b end (Task 6)

Runs 2026-12-08 at 5b4044a (Phase 4b Task 5's fix wave ce7297f, plus 3ea146e W16 and the two test fixes below), on
the shipped remote runtime. Commands with `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`, Flutter and the Android SDK
on PATH; run.cloud through the `runcloud` CLI 0.2.232 only.

- **`PIDROID_REQUIRE_AUDIT=1 scripts/test.sh`: PASS** in 36m26s (21:24–22:00 UTC), Flutter and Android steps run:
  runtime-js 307; `cargo fmt` and the `frb_hidden!` rustfmt check clean; cargo deny advisories, bans, sources ok; npm
  audit clean but the listed zod ignore; no-test-hooks 1/1 and `--lib` 226/226; workspace with test hooks 1871
  passed, 6 skipped; remote-runtime pass 128 passed, 2 skipped; Flutter 480 passed; frb and Pigeon fresh; Gradle unit
  tests and both x86_64 APKs; `gen-notices --check` current; `release-check.sh` passed on the unsigned release with the
  debug APK as control ("no ChatGPT method", `PIDROID_OPENAI_SIWC_CLIENT_ID` unset), its 11 certificate cases passed;
  the release core holds none of 14 bundle patterns.
- **Failures found and fixed (G1: each its own commit; test faults, no product change):**
  1. `pidroid-cli::cli budget_and_usage` still expected the old 1000 requests / 1 GiB defaults (Task 2 ran only its
     focused suites) — e33daa4.
  2. `adversarial_spend::async_runaway_ui_keeps_answering` failed "start did not finish within 120 s" (and 1 run in 3
     alone): the storm (P4-H1) stalls the agent's start as well as its turns. The reads now run during the start
     (`NotRunning` answers at once) and the turn is sent once it is done — 5b4044a. 6 of 6 runs alone and both
     runtime modes pass. Review fix round 1 split it into `async_runaway_ui_answers_while_start_stalls` and
     `async_runaway_ui_answers_while_a_turn_waits`, each asserting its stall (the 5b4044a version could pass without
     either).
  3. A third run stopped in the Android build with "No space left on device": `core/target/debug` had grown to 25 GB
     across the runs. Cleared (rebuildable); the fourth run above passed from a clean target.
- **Emulator `ui`: 38/38** (22:06:58–22:22:54 UTC, 15m56s with the build), 20 drives OK, longest gap 35 s. W16 table:
  `docs/perf/2026-12-08-phase4-cards.md` (19 shown, 19 answered). A first attempt ended at the emulator create with
  run.cloud `api_origin_unavailable` (HTTP 524); nothing was created.
- **Emulator `all`: 48/48** (4m34s), longest gap 11 s; `runtime_child_isolated` uid 99020, data `ENOENT`;
  `kill_resume_via_alarm` kill to answered 18,934 ms.
- **`splitlifecycle`: 2/2** (mid-turn kill: reopened 517.6 ms, fresh child; idle kill: 102.9 ms).
- **`splitprobe`: 1/1** (14m01s): main 200, child and important 201, control 250, all alive 11 minutes; strict line
  `not met at 11 of 11` (the ruled +1), as at the Phase 4 end.
- **`perf`: 6/6:** boot medians of 5: source 1,067.7 ms, bytecode 858.5 ms, preinstalled 512.2 ms (`runtime_spawn`
  about 118 ms of each); `turn_times` passed.
- **`scripts/emulator-release.sh --update`: PASS** (22:58–23:14 UTC) on the restore-state path (F1): release-check
  on the key-A-signed release n (v2, v3; its SHA-256 `3114e4a9…3620`); the debug pair's `update_check` read back
  `update-check`, the sealed secret and the grant with the core `running`; the release n and n+1 showed Home; key B over
  n+1 was refused (`http_502`). `update_check` runs only here (G17).
- **R5 / G8 on the final build:** the release core and runtime libraries carry the same bundle digest
  (`86114ae71054f27b95f609f5eb32f5c998583a4164ef698de961ccfe6de02146`, found once in each of the four libraries of the
  release and debug APKs), and the release APK starts to Home. The release build was checked only with
  `PIDROID_OPENAI_SIWC_CLIENT_ID` unset; the set case (ChatGPT present) was not rebuilt here (Task 1 ran it).
- **Suite sizes (G5, F31):** `ui` 38 and `all` 48, as planned; Tasks 1–5 added no test to either (Task 1's
  `update_seed`/`update_check` and Task 4's suites are outside them). Every emulator was deleted;
  `runcloud android list --json` is `[]`. The throwaway keys' temp dir is gone.

### Ignored adversarial tests (F30)

**1** `#[ignore]`d adversarial test (`grep -rn '#\[ignore' core/pidroid-core/tests/adversarial_*.rs`):

| Test | Finding | §9 row |
|---|---|---|
| `adversarial_spend::async_runaway_ends` | P4-H1: a `setInterval` storm is never ended (no cumulative CPU budget); it stalls the agent's start-up and its turns | P4-H1 (`SPEC` §9 "Rows added in Phase 4"; Phase 4b Task 2 above). Open; in Known limits |

The other `#[ignore]`d tests in `core/` are measurements or the fixture capture (`spike_cold_boot_ms`,
`boot_times_source_vs_bytecode`, `turn_times_cross_check`, `capture_release_fixture`, codemode's
`measure_polls_per_second`), not adversarial.

### Decisions 1–33: changes

Unchanged unless listed (Phase 4 plan numbering).

- **1 (build order):** unchanged; Phase 4b ran Tasks 1–5 in strict order, then the whole-branch review and one fix
  wave, then Task 6.
- **12 (pins in `mcp.json` 2):** the refusal of a version 1 file now uses the "Clear storage" text (G20), not "delete
  the data directory".
- **17 (sign-in identity):** built as a compile-time cfg (`pidroid_siwc`, F17, G9): `CHATGPT`, its const and `app.rs`'s
  use are absent unless `PIDROID_OPENAI_SIWC_CLIENT_ID` is set; positive-control greps on the debug `.so`.
- **18 (data policy):** a fixture now exists (`datadir-2.0.0`, G22) with a format inventory pinned to it (G19), a
  restore action (R3) and tests for a newer stamp and sync-before-stamp (R4). "No previous-version fixture" stands for
  Durable: there is no older release.
- **19 (backup on a full disk):** unchanged text; the check now ignores PiDroid's own stale partial copies (fix wave).
- **22, 23 (signed release, update):** the update path is `delete --save-state` then `create --restore-state
  --install-asset` (F1); `launch-app` answers `API 502` for the release build, so the script starts it from the
  launcher. The release checks are a standalone `scripts/release-check.sh <apk>` (R1).
- **25 (spend cap):** 300 requests and 100 MiB a day, as decided; the Copy ends "Settings → Budgets." (G18, the page's
  title).
- **28 (Play policy):** owner items, unchanged.
- **30 (APK size):** closed by Phase 4 Task 12: the release `libpidroid_core.so` holds no engine or bundle (F16 check).
- **31 (cancel during the exchange):** built and pinned in both directions (W13, Task 3).
- **33 (journeys):** happy paths only, unchanged. No journey needed a change for the composer's Stop button (no journey sends a second message while a turn runs) or for the 300-request default (`ui` 38 of 38; J17, `budget_limit_and_count`, raises the limit to 500 after every other journey has run, well under 300).

### Departures from `DESIGN` (F30, one by one)

1. **W5 identity field and allow-list (D17):** none; ChatGPT is compiled out unless its client id is set at build time.
2. **W8 `licenses` (D24):** not checked until the owner picks a license.
3. **W10 previous-version fixture (D18):** none (no previous release); the `datadir-2.0.0` fixture is captured now
   and is the previous version for every later release.
4. **W10 narrowed to Durable's `harness.db` (D18, G20):** PiDroid's own formats are refused, not backed up, until the
   owner ends the pre-release policy (the tag-day block in `docs/release/checklist.md`).
5. **The "delete the data directory" refusals (G20):** the plan kept them until the owner sets the release date. Actual
   outcome: Task 5 replaced every one with "clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage &
   cache → Clear storage)", since an Android user cannot delete a data directory; the refusals themselves stay (the
   format freeze) until the tag-day block.
6. **Signing with a throwaway key in a cloud session (G15, G20):** `emulator-release.sh` makes RSA 4096 keys in a
   `mktemp -d` its EXIT trap removes, for emulators only; no throwaway-signed `app.pidroid` goes on a phone.
7. **W11 review document (D28):** none; the Play checks are owner items.
8. **C2 re-arm (D14):** re-arms only on a content change the user did not cause.
9. **C3 shield (D15, amended):** the shield holds while a card or a Settings page that grants or raises something is
   on screen, not app-wide.
10. **M1/M3/M4 gates (D8):** recorded, not gating; only M2, M7 and M5 gate.
11. **The no-go row (D9):** unused (go).
12. **Emulator class D (D20):** other-UID attacks on the Pixel (item 39); static checks of exported components,
    `FileProvider` roots, pending intents and `taskAffinity`/`launchMode` in `ClassDStaticTest` and `release-check.sh`.
13. **M5 without Doze (D3):** Doze on the Pixel (item 38).
14. **The data check on the debug variant (D23):** the update read-back (`update_check`: conversation, sealed secret,
    grant) runs on the debug pair; the release pair checks Home and the key-B control.
15. **W7 first-run line (D26):** on Providers, Budgets and a snackbar after the first credential (not after a custom
    provider's: Task 2 minor, can wait).
16. **W15 notices now (D27):** Rust and npm notices plus `api-bridge-client`; the AndroidX and kotlinx notices are a
    release-blocking checklist line (G21: Apache-2.0 asks for them), as is PiDroid's own entry (owner's license).
17. **The server-wide MCP notice (F6):** one Inbox notice per server change, not per tool.
18. **Class H's path list (F2):** MCP and `net:`-granted traffic is not metered (Known limits, "Spending").
19. **F3(c):** a tag-only claim is refused when the named provider has a key or sign-in; the residual (a keyless custom
    provider's route, the user's own account) is in Known limits.
20. **W16's count (F26):** counts the cards each journey showed and answered through the integration test's helpers
    (`docs/perf/2026-12-08-phase4-cards.md`), not every card the app drew.
21. **F32:** a restored older export migrates with no copy.
22. **The `#[ignore]` route for findings:** one ignored adversarial test, listed above with its §9 row.
23. **G8 (Task 5):** class G compares `policy.db`'s state tables, not the file's hash.

Pixel items 38, 39, 39a and 40 are required before the tag (`docs/release/checklist.md`).

### Preflight rulings: outcomes

- **F1:** the restore path worked (Task 1; this run below); the MCP install fallback was not needed.
- **F2, F3, F25:** closed before this task (Phase 4 Task 9; Phase 4b Tasks 2 and 4).
- **F14:** `splitlifecycle` and `splitprobe` run by name below; they stay outside `all`.
- **F26, F27:** W16 lines and table (3ea146e); `SPEC` cited by section and row text.
- **F30, F31:** above and below.
- **G1:** carry a built in Task 4 (with the Stop button); this task made no product change; the two failures this task's runs found were test faults, each fixed in its own commit (e33daa4, 5b4044a).
- **G2:** W13 done in 2h; `cancel_after_store_is_done` added (Task 3).
- **G3:** About's Known limits is a bundled copy; no Settings page calls `Gateway.openLink` (Task 2).
- **G4:** i, j done (Task 3); k done (Task 1, `rustfmt --check` on `frb_hidden!` files); l and m can wait (m: display only).
- **G5:** counts below.
- **G6:** cited by section and row text.
- **G7:** backpressure (Task 4).
- **G8:** `{durable, bundle_sha256}` equality check (Task 5); the x86_64 release and debug APKs built at 5b4044a carry the same digest (`86114ae7…e02146`) in `libpidroid_core.so` and `libpidroid_runtime.so`, and the release build starts to Home on the emulator (below).
- **G9:** cfg and positive-control greps (Task 1); re-checked below (R5).
- **G10, G11, G18:** Known-limits lines by task; `UiBudget.line`; "Settings → Budgets."
- **G12:** every runtime-facing adversarial suite is in the remote pass (spend, oauth, boundary, egress, persist).
- **G13:** each brief opened with a dated upstream check.
- **G14, G15, G17:** done in Task 1.
- **G16:** `app_test.dart` changed here (the `CARD` lines).
- **G19, G22:** format inventory and `datadir-2.0.0` (Task 5).
- **G20:** records above (departures 4–6); "Clear storage" copy everywhere (Task 5 and the fix wave).
- **G21:** `gen-notices --check` after `anytype-client.sh`; AndroidX and kotlinx notices release-blocking (checklist).
- **G23:** pinned and the residual documented (Task 4).
- **R1:** `scripts/release-check.sh` (Task 1). **R2:** sent to the owner (owner item 1). **R3, R4:** Task 5.
- **R5:** below.

### Findings and §9 rows (Phase 4 Task 9 and Phase 4b Tasks 2–5)

| Where | Finding | Status |
|---|---|---|
| Phase 4 Task 9 | F3(c): a tag-only provider claim with a literal credential reached a keyed provider | Fixed in Rust; residual in Known limits |
| Phase 4 Task 9 | Fix round I1: a credential under another header or param on a bound provider's route | Fixed (refused unless P's own placeholder); a credential under an unlisted name is in Known limits |
| 4b Task 2 | P4-H1: a `setInterval` storm is never ended; it stalls start-up as well as turns (seen in Task 6) | **Open, §9 row P4-H1** (`SPEC` §9), test ignored, Known limits |
| 4b Task 3 | A refused request renewed a sign-in's tokens | Fixed (`prepare_hop` order) |
| 4b Task 3 | hyper's own 431/400 did not count toward the listener cap | Fixed |
| 4b Task 4 | A granted `net:` hop reached the sign-in listener | Fixed (`sign_in_gate`) |
| 4b Task 4 | Stop could not end a hostile child; no Stop in the UI | Fixed (carry a, Stop button) |
| 4b Task 4 | A discarded stopped turn replayed in the fresh runtime | Fixed (`Conversation.abort`) |
| 4b Task 5 / final review | A stale partial copy counted against the free-space check | Fixed (fix wave) |

Open items carried by the ledger, ruled here: P4-H1 (§9 row, Known limits); **no total disk quota** (per-database
quotas only; ruled can wait, no §9 row: a full disk refuses writes and the backup refusal names the space); **five
packages without license files** (their declared license is stated in the notices; ruled acceptable, re-checked at
the tag with the notices line).

### Fable's advice at each review (Phase 4b)

- **Preflight (G1–G23):** 13 adopt, 10 amend, 0 reject, and five missed risks R1–R5 (`fable-4b-preflight.md`).
  Ruling: every ruling adopted as amended, and R1–R5 adopted (R2 to the owner).
- **Per-task reviews, the whole-branch review and its fix wave:** Fable was not consulted; no finding was a close
  priority call (no Critical, one Important at the final review, fixed). The controller ruled alone and recorded each
  ruling in the ledger.
- **This task:** not consulted; nothing needed weighing beyond the rulings above.

### Part B: final status

**Go, provisional until the Pixel run (item 38)** (Phase 4 Task 11, numbers in that section and in `SPEC` §7.1):
M2 −1.9 to +2.2 ms against 16 ms, M7 −1.0 to +3.1 ms against 50 ms, M1 +11.7/+12.3 ms per turn T, M3 +135/+162 ms,
M4 +29/+39 MiB. No batching. Phase 4b built on it (Stop discard, backpressure, the `Start` build check); this phase's
runs are all on the remote runtime. Every emulator run below is on the shipped remote runtime; `splitprobe` and `splitlifecycle` show no change.

### Owner items and "also waiting"

1. The release signing key and the package id (R2; urgent, unrecoverable).
2. The license (blocks `LICENSE`, PiDroid's notices entry, `cargo deny` licenses, the SIWC route).
3. The release date and channel (the format freeze: the tag-day block).
4. A vulnerability-report channel.
5. The Anytype client publish date.
6. Whether the repo is public.
7. SIWC acceptance (Decision 17).
8. Pixel items 38, 39, 39a and 40 (required before the tag).
9. The Play-policy checks (`DESIGN` "Play-policy review" 1–9).

Also waiting: a privacy-policy URL for client registrations; the AndroidX and kotlinx notices (release-blocking,
G21); the Part B ruling only if the Pixel misses.

### Upstream re-checks (carry f)

- `@a2ui/*` (npm, 2026-12-08): `@a2ui/web_core` 0.17.0 and `@a2ui/agent` 0.3.0 are still the latest; web_core still
  depends on `zod ^3.25.76` (zod's latest is 4.6.7). The GHSA-mrhx-c7xc-m3w5 ignore stands, as ruled, to the Phase 5
  end; pi-ai 1.8.0's SDKs also bring zod 3.25.76.
- Phase 4 Task 2's advisory findings: serde_json RUSTSEC-2026-0649/0650 (bumped to 1.0.157); crypto-bigint
  RUSTSEC-2026-0387 and curve25519-dalek RUSTSEC-2026-0620 (cleared by age 0.13); the yanked pin-project-lite 0.2.19
  (replaced). At 5b4044a: `cargo deny` advisories ok, bans ok, sources ok; `npm audit` clean but that one listed ignore.

### Deferred minors (`DESIGN`'s triage rule: defer unless it changes what a user or attacker can do)

- **Fixed before this task (the fix wave):** the final review's Important and Minors 1–3, and T5 backup-page status,
  T4 B-M1, T4 B-M3.
- **Carry h (Phase 4 minors):** taken where a task touched the file (Task 1: the `debug.rs` doc comment; Task 4: the
  runtime-child minors, carries a and b). The rest **can wait**, by name: Phase 4 Task 1 perf-doc wrap; Task 2 npm
  ignore expiry in prose (re-checked above), offline `cargo deny` skip, npm error labels, no age 0.12.1 fixture; Task 4
  cross-server redirect refusal not audited, permissive `Ok` arm, taint shows "asks" until reconnect, 256-id cap,
  Starlette redirects (Known limits); Task 5 forked grandchild thread, blocking kill, `Resolved`/`ModuleReply`
  inconsistency, reply-name check, wire proptest branches, `TimedOut(0)`, `Unavailable` vs `Failed`; Task 6 review
  leftovers (the site-label carry is done); Task 7 vacuous hostile-string check (superseded by G9's positive
  controls), JNI/pipe/fd leaks on failure paths, bridge doc order, isolation read timeout; Task 8 non-opaque route
  (none today), lifecycle gate test, review leftovers (Pixel 39a); Task 9 `%6Bey` etc. tests, lookalikes, markdown and
  notification exits (by design); Task 10 `setsid`, `ext:` culprit, `load_bytecode` bundle match (now the `Start`
  check), tests after code; Task 11 shared stats, newest-child memory, per-turn summaries, M2 timestamp; Task 12 and the
  final review: `close_restarts_nothing`, the 256-character page-vs-pin gap (in Known limits).
- **Phase 4b Tasks 1–5:** every "can wait" row of `final-review.md`'s triage stands as ruled there, by name; the
  final review's two later notes (an undeletable restore leftover fails the agent start with an I/O error; an archive
  import still accepts `.harness-restore-*`, removed next start) can wait.
- **Carry l** (pin check before the Anytype APPROVE launch) and **carry m** (display only) can wait (G4).
