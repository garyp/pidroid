# Plan 2b — rulings and owner decisions made during execution

Every decision recorded in the plan 2b execution ledger (`.superpowers/sdd/2026-12-01-pidroid-v2-phase2b-sandbox-tests/progress.md`) and its pre-flight scan (`preflight.md`, Q1–Q24), in order. Owner decisions start with "Owner". Rulings were made by Claude on the owner's behalf; each says what it costs if wrong. Limits accepted at the final review, and the notes for plan 2c, are in "Known limits / deferred" at the end.

## Owner decisions

- Owner 2026-12-01 (plan questions): all four answered as recommended. (1) A failing test suite refuses the proposal: the agent gets the failures as its tool error, and there is no card. (2) The test API is a vitest-shaped module implemented in PiDroid (`describe`/`it`/`expect`/`vi.fn`). (3) No files in 2b tests (no in-memory `ExecutionEnv` upstream; a temporary VFS root would be the sandbox's first real capability). (4) One `TasksBlocked` notice for all extensions that are off; its **Stop them** stops every task blocked on a missing definition.
- Owner 2026-12-01: execution subagent-driven, as in 1d and 2a.
- Owner 2026-12-01 (app notes): a UX batch (model and thinking picker, drawer navigation, one web prompt, bubble scrolling, A2UI checkbox, date picker) runs after plan 2b and before plan 2c. A first note paused 2b after Task 1; the owner's correction the same day: do not pause 2b. The UX batch plan (d1db54b) records the owner's answers (fixed default model and thinking in Settings; notification "Allow site once").
- Owner 2026-12-01 (Task 5): keep PiDroid's own vitest-style test library (confirmed after asking why not vitest itself: vitest needs Node).

## Pre-flight rulings (Q1–Q24)

All accepted as written in `preflight.md`. They correct plan text against the code as built. Cost if wrong, unless stated: small rework in the owning task.

- Q1 (Task 1): `converter_errors_are_typed` changes with Task 1: a timeout now gives two calls and a refusal. Cost: none (the suite would fail until someone edited it).
- Q2 (Task 2): the "previous files" note is tested with a changed installed file (`PinMismatch`), not a mode-000 directory, since tests run as root. Cost: the I/O wording goes untested.
- Q3 (Tasks 3, 5): one constant for the 30 s wall (`SANDBOX_WALL`); no `TEST_RUN_TIMEOUT`. Cost: none.
- Q4 (Task 4): `build.mjs` owns the vitest name list in the import map; `ext-test.ts` exports `testModules`; `pidroidMock` takes its keys from the real binding. Cost: none.
- Q5 (Task 5): the reference test checks `share.mock.calls[0][0]` with `toEqual({ path })` and `toHaveBeenCalledTimes(1)` (the extension passes `context` second). Cost: none.
- Q6 (Task 5): the never-settling case uses a 500 ms case timeout inside the 3 s wall. Cost: none.
- Q7 (Task 5): `tests_hold_no_capabilities` keeps only its in-JS assertions (`ExtTests` has no device or audit to observe; Task 3 checks the empty host table). Cost: none.
- Q8 (Tasks 5, 7): `core/pidroid-core/Cargo.toml` goes in both commits (new `[[test]]` targets). Cost: commits that do not build their tests.
- Q9 (Task 6): the fixtures' `test.ts` (greeter, notifier) become vitest suites; the greeter's passes a stub `env` through upstream `HarnessOptions.env`. Cost: small test edits.
- Q10 (Task 6): the two 2a load-failure tests guard their prelude so it fails only in the agent runtime (`"mock" in share`). Cost: the tests rely on the mock marker.
- Q11 (Task 6): the other `stage` callers (`ext_loader.rs`, `tool_views.rs`, `export.rs`) pass `api_stamp()`; `chat_fixtures.dart` shows a passing tests line. Cost: none.
- Q12 (Task 6): `propose_extension` checks the draft's manifest and card first, then runs the tests, then stages. Cost: none (keeps the 2a refusal texts; no sandbox run for a bad manifest).
- Q13 (Task 6): the docs test checks the `test` section's specs and every `vitest` export, not every pi-ai name. Cost: none.
- Q14 (Tasks 5, 7, 8): `AgentConfig::debug_ext_tests_hold` hands a gate to `ExtTests` at build (a run waits there after taking the permit); `ExtTests::debug_runs()` counts runs. Cost: one config field.
- Q15 (Task 7): `Agent` keeps the re-test pass's `JoinHandle` and aborts it in `close` and `Drop`. Cost: a few lines.
- Q16 (Task 7): no `debug_set_tests_stamp`; tests call `set_tests_stamp(name, version, "old")`. Cost: none.
- Q17 (Task 8): `src/entry.ts` re-exports `blockedTasks` and `abortBlockedTasks`. Cost: none.
- Q18 (Task 8): `refresh_blocked_notice` is not called from `turn_off` (sync, no `Parts`); the end of each boot and of the pass cover versions turned off at load. Cost: none.
- Q19 (Task 8): `nap` takes its sleep in ms (60,000 in the stop test). Amended by the Task 8 fix-round ruling: the turn-on test also naps 60,000 ms. Cost: none.
- Q20 (Task 9): `runtime-js/dist` is not committed (ignored; `build.rs` embeds it). Cost: none.
- Q21 (Task 9): PiDroid imports `chord/context`, `chord/sqlite`, `chord/telemetry-sqlite` and `chord/json`; Task 9 checked the 1.7.0 changelog for all four. Cost: none.
- Q22 (Task 9): no `upgrade_retests_installed_extensions` (Task 7 covers any stamp that does not match). Cost: none.
- Q23 (Task 10): no `ext_tests_op_parses`; `ext_tests_in_sandbox` is the test. Cost: none.
- Q24 (Task 3): `runs_on_its_own_thread_with_only_its_host` states `load_bundle: false`. Cost: none.

## Rulings during execution

- Ruling: accept Q1–Q24 as proposed. Cost: small rework in the owning task.
- Ruling (Task 3): the sandbox's shutdown sets the tripwire before `Shutdown`, so a job that keeps resetting its CPU slice still ends at the wall; out-of-memory is narrowed to "the exception is `null` and the heap refused an allocation" (in `js_error`), not engine-wide; `catch_unwind` around `modules.load`; a 2c note on the quickjs-wasi remote side (below). Cost: a `throw null` after an earlier, caught heap refusal is reported as `HeapExhausted` and may blame the earlier extension (accepted).
- Ruling (Task 3, fix round 2): a call cut off by shutdown during synchronous JS is `Poisoned`, not `CpuBudgetExceeded`. Cost: none found.
- Ruling (Task 5): a test report over 1 MiB is refused (`its tests reported too much output`) before Rust parses it; `runTests` cuts names and errors to about 300 characters; `TestReport` keeps at most 50 names of each kind plus the full counts. The failing form of `card_text` is dropped (Task 6 owns that copy). Cost: a suite with more than 50 cases shows only the first 50 names.
- Ruling (Task 6): a tidy-up commit for the review's minors 1–6 (a stray assert argument, `cargo fmt`, one cut instead of two, cheap pre-checks for an already-installed version and `MAX_PENDING` before running tests, the tool description mentions tests, the docs mention the Unavailable text). Minor 7 (restore does not type-check `tests_stamp`) deferred. Cost: a crafted archive with a non-text stamp fails later, in `versions()`.
- Ruling (Task 7): one rule for blame (`v.active` ? `turn_off` : `record_failure`) in `hot_load` and in `activate`'s failed re-test; `skip_extensions` re-checked under `parts.read()`; the re-test runs outside `Settings::activation` (taken only to check the row again and act on the result), so **Turn off** never waits for a sandbox run. Cost: a run whose version changed meanwhile is wasted.
- Ruling (Task 8): `all_active_loaded(settings)` (extensions not skipped, store readable, every active version not turned off is loaded) replaces `retests_due`; the notice is added only when it holds; `stop_blocked_tasks` takes `activation`, refuses with "An extension is still loading; try again shortly" unless it holds, and aborts and dismisses under the lock. The turn-on test naps 60,000 ms and asserts the task is unblocked. Cost: while any active extension cannot load, blocked tasks cannot be stopped.
- Ruling (Task 8): `stop_blocked_tasks` also takes `parts.read()`, checks the predicate again and calls the runtime directly (no nested `with_runtime`), closing a check-versus-restart race that would orphan pending work. Cost: none found.
- Ruling (final review): the final fix wave is M1–M4, `cargo fmt --check` in `scripts/test.sh`, and this document; not deferred to the UX batch (small, local). `App::shutdown`'s timeout while `resume()` is awake: leave (restore path only). Cost: as listed under Known limits.

## Rulings in the final fix wave (2026-12-01)

- Ruling (M1): one deadline per run. `ExtTests::run` wraps the transpile in `tokio::time::timeout(limits.wall)` and gives the sandbox what is left; a transpile still running at the cap is `TestError::ConverterFailed("its tests failed to load: preparing its files took longer than 30 s")` (a proposal refuses; a re-test or activate treats it as Unavailable), while a sandbox timeout stays `Failed` with `its tests did not finish within 30 s`. `load_version`'s `EXT_LOAD_TIMEOUT` covers the pin check and transpile too; a prepare still running at it is `Loaded::Unavailable` (the version stays active but unloaded, converter slowness being transient; UX batch Task 0), and only a cap hit during `load_module`/`install` turns the version off with `it used too much time or memory while loading`. Neither restarts the runtime (nothing was loaded into it). The blocking transpile is not cancelled: it runs on in the background after the timeout (each converter call is still capped at 10 s, and the results fill the cache). Cost: on a device whose converter is slow enough, an extension with many files stays unloaded until the cache fills; background converter work can make the next call (including HTML-to-text and image conversion) see Busy.
- Ruling (fix-wave re-review, Important, carried to the UX batch as its Task 0): a time-cap hit during the transpile phase must not turn a version off (plan 2a ruling 1: converter slowness is transient). Load: transpile-phase cap → `Loaded::Unavailable`; only a cap hit in `load_module`/`install` turns it off. Tests: transpile-phase cap → `TestError::ConverterFailed` (a proposal still refuses; a re-test or `activate` treats it as Unavailable with the M2 load error); a sandbox `TimedOut` stays `Failed`. No second fix wave per the process; the UX batch runs next, before any release. Cost if wrong: until then, a cold cache after an app update on a slow device can turn off large extensions (recoverable with Turn on).
- Ruling (M2): a re-test in the pass that could not run records the load error `its tests could not run yet; turn it off and on to retry (<why>)`, cleaned like other load errors, with no notice. A later pass or activation that passes clears it (`hot_load` clears any load error). Cost: none found.
- Ruling (M3): copy `<n> task(s) cannot run because the extension that runs them is off or no longer defines them. Stop them so their conversations can continue, or check the extension in Settings → Extensions.` `PolicyStore::sync_blocked_notice(count)` keeps the one notice in step, in one transaction: an open one takes the new count; with none, or a dismissed one standing for fewer, a new one is added; a dismissed one standing for more drops to the count; with 0, every open one is dismissed and the newest stands for 0. So a dismissed notice comes back only when more tasks are blocked than it stood for. Not called (beyond count 0) while an active extension is not loaded. Cost: counts, not task identities: one task stopped and another blocked in between keeps the notice dismissed.
- Ruling (M4): `TranspileError::FailedTwice` (the converter timed out or crashed on one file twice in a row) and `TestError::ConverterFailed` are typed. A load and a proposal treat them as before (refused); a re-test treats them as Unavailable, so it records M2's load error and does not turn the extension off. Cost: an extension whose file always crashes the converter stays on, unloaded, with that load error.
- Ruling (item 5): `scripts/test.sh` runs `cargo fmt --all --check` for the core workspace before the core tests. Cost: none.

## Known limits / deferred

Accepted at the final review (triaged "leave"):

- Task 1: the doc wording of `TranspileCache::get`; the `EXT_LOAD_TIMEOUT` premise (the real gap was M1, fixed); the busy-then-timeout path is untested.
- Task 2: the note line can push the diff one line past its caps; the `PREVIOUS_UNREADABLE` I/O branch is untested (Q2).
- Task 3: `SandboxError::Start`'s doc; `TimedOut` reports 0 s for a wall under 1 s; a `throw null` after a caught heap refusal blames the earlier extension (accepted by ruling).
- Task 4: `show(undefined)` quoting; a synchronous infinite loop in a test is ended by the 2 s CPU slice.
- Task 6: restore does not type-check `tests_stamp` (a crafted archive only).
- Task 8: `Agent::stop_blocked_tasks` does not check the notice kind (`App` does).
- Task 9: source comments still cite pi-durable 1.6.1 paths (still true in 1.7.0).
- `App::shutdown` times out ("calls in flight did not finish") while `resume()` stays awake for a sleep inside the runtime's 120 s grace window: restore path only, at most a 15 s wait, no work lost. Later: shutdown pauses `resume()` first.
- Fixed in the plan: the Task 2 merged doc comment and the Task 5 surrogate cut (in Task 6); `cargo fmt --check` and the stale "still loading" notice (Task 8, via M2) in the final fix wave.

Declined to judge (accepted residuals):

- The tests stamp does not cover PiDroid's own adapter, mock and runner code (owner accepted).
- Tests can be empty or patch themselves: a quality gate, not a security boundary.
- Prototype pollution inside one sandbox job's shared realm affects only that job's own report.
- `ExtensionFailed`'s title on a failed rollback (2a behaviour); `console` is undefined in extensions (pre-2b).
- The 128 MiB sandbox heap beside the agent's heap on low-end devices (needs device data).
- A caught heap refusal counts as `Limit` in the sandbox (accepted at Task 5).
- PiDroid's own vitest subset (owner confirmed).
- `missingTasks` re-implements upstream's `#fit` for sleeping and waiting tasks, because upstream `inspect` reports a task blocked only after it wakes (pi-durable 1.7.0 `RegistrySnapshot.task`).

Notes for plan 2c:

- Codemode runs in the sandbox (`core/pidroid-core/src/runtime/sandbox.rs` module doc). Upstream pi-codemode's `RemoteCodemodeSandbox` (`dist/runtime/remote.d.ts`, 1.6.1 and 1.7.0) makes one RPC call per execution: `remote.execute(request, exchange)` runs the VM and calls back `exchange(messages)` once per tool call and once with the terminal message. That maps onto one `SandboxJob` per execution, `execute` as its export and `exchange` as a job host function.
- Upstream's remote side (`serveCodemodeRemote`) needs a quickjs-wasi wasm module (`CodemodeServeOptions.wasm`, `remote.d.ts` L79–80; `WorkerData.wasm`, `dist/runtime/protocol.d.ts`), so 2c writes its own remote side speaking that file's `VmStartData`, `WorkerToHostMessage` and `HostToWorkerMessage`.
- The UX batch (owner, above) runs before 2c.
