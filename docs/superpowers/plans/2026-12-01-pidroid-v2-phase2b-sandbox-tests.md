# PiDroid v2 Phase 2b (Sandbox Runtime and Extension Tests) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run every extension's `pidroid.test` suite in a separate, capability-free sandbox runtime against the real bundled Pi Durable: before the install card (whose results it shows), when PiDroid's bundled packages change (turning failures off), and before an older version is turned on; then upgrade the Pi packages to 1.7.0 as the first real exercise.

**Architecture:**

- **`SandboxRuntime`** (spec §6.3, §7.8) is a Rust trait with one call, `run(job)`. Its QuickJS implementation spawns a fresh engine on its own thread for each job (the existing runtime actor, with its own heap cap and CPU interrupt), installs only the host functions the job carries (none for tests), optionally loads the embedded bundle, loads one module, calls one export and shuts the engine down. It holds zero capabilities by construction (exploration §4.6). 2c reuses it for codemode: upstream's remote protocol is one call per execution plus an `exchange` callback, which maps to a job with one `exchange` host function.
- **Extension tests** use the 2a module loader in a sandbox mode (`ExtModules::sandbox`):
  - the same import map, so `@earendil-works/pi-durable` is the bundle's own instance;
  - `pidroid:*` served as mocks;
  - three test-only specs: `vitest` (a small vitest-compatible runner in the bundle), and pi-ai's `models` and `providers/faux`, so a test drives a real `Harness` on `MemoryStorage` with the faux provider, as upstream's own examples do.
- **When tests run:**
  - `propose_extension` runs them before staging; the card shows the result, and a failing suite is a tool error with no card (Owner question 1).
  - Each installed version records the **API stamp** it last passed under: the bundled package versions plus a hash of the import map. At start, a version whose stamp differs is not loaded. A background pass re-tests it after boot (`resume()` is never blocked), then hot-loads it or turns it off with a notice. `Agent::activate` re-tests a stale version first (rollback, restored backups).
- **Blocked tasks.** Tasks blocked because their extension is off (`missing_task`) get one Inbox notice whose **Stop them** aborts them with upstream `Harness.abortTask` (P21).

**Tech Stack:**

- Rust 1.97.0 core and rquickjs 0.14.0 (pinned; 0.15.0 of 2026-11-27 is under two weeks old and not needed);
- runtime-js on Pi Durable, pi-ai, pi-schema and chord 1.6.1, moving to **1.7.0** (Task 9), and `@a2ui/agent` 0.2.1;
- Flutter 3.50.1 and frb 2.13.0;
- no new dependencies.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §6.3 (`SandboxRuntime`), §7.7 ("Version changes", "Hot reload"), §7.8 (sandbox runtime, extension tests, entry criterion), §7.10 (the authoring loop), §10 (targets: "extension without rebuild, the Phase 2 authoring-loop test"), and [exploration §4.6](../specs/2026-11-25-capability-permissions-exploration.md) ("Extension tests: mocked `pidroid:*` modules").

**Inputs:**

- [Phase 2 overview](2026-11-28-pidroid-v2-phase2-overview.md) §2b and "Cross-plan rules";
- [plan 2a](2026-11-28-pidroid-v2-phase2a-extension-loader.md) and its [rulings](2026-12-01-pidroid-v2-phase2a-rulings.md): every "Plan 2b follow-up" is a task or step here (table in Self-review); P21 is Task 8;
- `CLAUDE.md`: check upstream first, the dependency policy, no migration code.

## Upstream cross-check (2026-12-01)

Versions checked on npm and crates.io today; 1.7.0 tarballs unpacked with `npm pack` into the session scratchpad `up/`.

| Area | Checked | Finding | Used in |
|---|---|---|---|
| pi-durable | 1.6.1 (pinned) vs **1.7.0** (latest, 2026-11-27) | `CHANGELOG.md` 1.7.0 empty; `dist/` differs only in `harness/usage.js` (`imageOutput` summed). **No `deleteConversations` or `secureDelete`** anywhere in 1.7.0 `dist/` (earendil-works/pi#11026 not released). | Task 9 |
| pi-durable `MemoryStorage` | 1.7.0 README "Quick Start" L46–75, "Storage" table L1024 | `Harness.open(new MemoryStorage(), { models, registry: createRegistry() }, context)`; "Nothing is persisted". Exported from the package root (already in `dist/import-map.json`). | Tasks 4, 5 (the reference test) |
| pi-durable tests style | README "Examples" L1098–1146 | Extensions are tested as runnable programs on a `Harness` with "the faux provider" (`test/examples/*.ts`); the conformance suites register with "any Vitest- or Jest-compatible runner" (`registerStorageConformance(runner, …)`, L1062–1066; `dist/testing/runner.d.ts`: `{ describe, expect, it }`). `dist/testing` holds only Storage/ExecutionEnv conformance and benchmarks, which test hosts, not extensions. | Task 4 (vitest-shaped runner whose `{describe, it, expect}` also fits `StorageConformanceRunner`); `/testing` not offered to tests |
| pi-durable env | `dist/env/index.d.ts`, README "Environment" L531–566; pi-env 1.7.0 `dist/` | No in-memory `ExecutionEnv` upstream (only Node, remote and SSH envs); "Without an environment, the built-in tools fail with an error result". | Owner question 3: tests get no env |
| pi-durable inspection and abort | 1.7.0 `dist/harness/types.d.ts` L797–836 (`TaskInspection`, `blocked` with `reason: "missing_task" \| "task_too_old" \| "migration_failed"`, "aborting it settles it as `orphaned`"), L942 `inspect()`, L948–951 `abortTask(id)` | A task whose kind no installed extension defines is `blocked: missing_task`; `abortTask` settles it `orphaned`. | Task 8 (P21) |
| pi-ai faux provider | 1.7.0 README "Faux Provider for Tests" L1568–1640; `dist/providers/faux.d.ts`; `package.json` exports `./models`, `./providers/*` | `fauxProvider()`, `fauxAssistantMessage`, `fauxText`, `fauxToolCall`; `createModels().setProvider(faux.provider)`. | Tasks 4, 5 |
| pi-ai, pi-schema, chord | 1.7.0 | pi-schema: empty changelog. pi-ai: provider changes (`api/*`), none in `models` or `providers/faux`. chord: breaking changes in remote contracts, `PROTOCOL_VERSION` 2 and `SyncFileSystem.flushFile`; PiDroid imports only `chord/context` (1.7.0 adds `abort-origin`). | Task 9 |
| pi-codemode | 1.7.0 `dist/runtime/remote.d.ts` L1–40 | "Protocol, one RPC call per execution": `execute(request, exchange)`, the VM calls `exchange([...outputs, call])` per tool call. | Task 3 (`SandboxJob` carries host functions, so 2c's `exchange` is one) |
| pi-coding-agent | 1.7.0 `dist/core/extensions/virtual-modules.js` | Extensions get the host's module instances (2a Task 7). | Task 5 reuses 2a's map |
| vitest | 5.1.2 `dist/chunks/plugin.d.*.d.ts` L3845–3850 | `testTimeout` default 5000 ms. | Task 4 (per-test timeout) |
| rquickjs | 0.14.0 `rquickjs-core/src/runtime/async.rs` L116 `new_with_alloc`, L173 `set_interrupt_handler`, L186 `set_loader` | Already used by `runtime/quickjs.rs` (`CappedAllocator`, the slice watchdog, `SourceLoader`) for every runtime. | Task 3 reuses `RuntimeHandle`, nothing new |

What upstream has no equivalent for, so PiDroid builds it:
- the sandbox runtime itself (upstream's sandboxes are Workers or Wasm; spec §7.8 option B);
- a test runner inside QuickJS: vitest needs Node. Task 4 serves a small `vitest`-shaped module with the Jest matchers `conformance.ts` already implements (Owner question 2);
- `pidroid:*` mocks and the API stamp.

## Scope decisions (made while writing this plan)

- **One engine per job, no pool.** A sandbox job spawns, runs and shuts down its engine. Tests are rare (a proposal, a version change), so start-up time matters less than a clean heap per run.
- **One sandbox job at a time** (`ExtTests` holds a one-permit semaphore). This bounds memory to the agent heap plus one sandbox heap.
- **The sandbox loads the same embedded bundle** (`BUNDLE_BYTECODE` as `agent`) for the real Durable. No second bundle is built, so the Durable under test is exactly the one extensions run on. Its host table is empty: `host.ts` finds no `__host`, and `fetch` rejects `fetch is unavailable: no fetch_open host function` (`shims/globals.js` L1260–1265).
- **Per-version API stamp, not one global "stored version".** Spec §7.7 compares "the stored versions of the bundled Durable and `pidroid:*` modules with the running ones". A stamp per version row does that per extension. It also covers versions restored from a backup and versions installed between the proposal and an update, and a crash mid-re-test only means the next start re-tests again. The `pidroid:*` part of the stamp is the import map's keys: tests mock `pidroid:*`, so only its shape can break a test.
- **Re-tested at start: active versions only.** Inactive versions are re-tested when the user turns them on (`Agent::activate`).
- **Transient failures re-test later.** A run that could not happen (converter busy, timed out or crashed once, files unreadable) leaves the version stale and unloaded until the next start's pass. Only the extension's own failure turns it off.
- **Converter retries (2a follow-up), read as:** inside one `TranspileCache::get`, a Timeout or Crash is retried once at once; a second Timeout or Crash on the same file is `Refused`. So the version is turned off at its first runtime build, instead of being retried at every build.

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2a apply unchanged**, among them:
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests (`test-key` against loopback mocks);
  - the runcloud CLI on API 36 for the emulator (`CLAUDE.md`: `npx runcloud asset push`, never the MCP upload tools);
  - frb API without data enums or `u64`;
  - trusted UI rules;
  - commits with explicit paths, never `git add -A` (P23), only on branch `claude/fervent-cannon-lvas0s`.
- **No migration code** (CLAUDE.md). `policy.db` goes to **version 5** (Task 6). Version 4 is refused with the existing "delete the data directory" error, and so is a backup archive holding a v4 `policy.db`.
- **No new dependency.** The Pi package bumps to 1.7.0 (Task 9) are version changes of existing pins.
- **Secrets never enter JS.** The sandbox gets no egress, no secrets, no VFS and no broker: its host table is exactly `SandboxJob::host` (empty for tests).
- **Keep it simple.** Each task adds only what its tests need. There is no permission redesign (O8) and no new capability.
- **Entry criterion (§7.8):** the reference extension's suite (`ask-before-sharing`) runs in the sandbox **within 10 s on the run.cloud API 36 emulator**. The time is recorded in `ui/android/README.md` (Pixel checklist item 36) and in "Entry criterion record" below (Task 10).

### Caps and values

| What | Value |
|---|---|
| Sandbox heap (`SANDBOX_HEAP_BYTES`) | 128 MiB |
| Sandbox CPU slice | 2 s (as the agent's); the bundle's load slice 20 s (`trusted_load_slice`) |
| One test run, wall time (`TEST_RUN_TIMEOUT`) | 30 s, bundle load included |
| One test case (`it(name, fn, timeoutMs?)`) | 5,000 ms by default (vitest's `testTimeout`) |
| Concurrent sandbox jobs | 1 (`ExtTests`) |
| Failures listed in a tool error | first 10, each error cut to 300 characters |
| API stamp (`ext::api_stamp()`) | `@earendil-works/pi-durable@<v> @earendil-works/pi-schema@<v> @earendil-works/chord@<v> @earendil-works/pi-ai@<v> @a2ui/agent@<v> map:<first 12 hex of sha256 of the import map's virtual, pidroid and test sections>`, written by `build.mjs` into `dist/import-map.json` as `"stamp"` |

### Test API offered to `pidroid.test` (sandbox only)

| Spec | Exports |
|---|---|
| `vitest` | `describe(name, fn)`, `it(name, fn, timeoutMs?)`, `test` (= `it`), `beforeEach(fn)`, `afterEach(fn)`, `expect`, `vi` (`vi.fn(impl?)`) |
| `expect(x)` matchers | `toBe`, `toEqual`, `toMatchObject`, `toBeTruthy`, `toBeFalsy`, `toBeDefined`, `toBeUndefined`, `toContain`, `toHaveLength`, `toThrow(substring?)`, `toHaveBeenCalled`, `toHaveBeenCalledTimes(n)`, `toHaveBeenCalledWith(...args)`; modifiers `.not`, `.resolves`, `.rejects` |
| `@earendil-works/pi-ai/models`, `@earendil-works/pi-ai/providers/faux` | the packages' own exports (names from Node, like 2a's virtual specs) |
| the 2a import map | unchanged (`@earendil-works/pi-durable`, `/tools`, `pi-schema`, `chord/context`, `@a2ui/agent`) |
| `pidroid:device`, `pidroid:surface` | mocks: `ext` is the extension's name; each function is a `vi.fn` resolving `{ shown: "sheet" }` (`share`, `notify`, `open`) or `{ updated: 0 }` (`update`). The extension's code and its test share one instance. |

The test entry is evaluated once. `describe`/`it` calls register cases, which then run in order. A file that registers no case fails with `its test file registered no tests`.

### Notices added or changed (copy, exact)

| Kind | Title | Body |
|---|---|---|
| `ExtensionFailed` (new reason) | `An extension was turned off` | `<name> <version>: its tests failed after PiDroid was updated: <test name>: <error>` (whole reason ≤ 300 chars, card-unsafe characters replaced, as `failed_to_load`) |
| `TasksBlocked` (new) | `Tasks are waiting for an extension` | `<n> task(s) cannot run because the extension that runs them is off or no longer defines them. Stop them so their conversations can continue, or check the extension in Settings → Extensions.` Action: **Stop them**. Comes back after a dismissal only when more tasks are blocked than when it was dismissed (final fix wave M3) |

### Card and tool copy (exact)

- Card `tests`: `passed: <n> test(s) in <s.s> s` (one decimal).
- `propose_extension` when the suite fails: `The tests failed (<f> of <n>), so nothing was proposed:` followed by one line per failure, `- <name>: <error>`. Other failures (load error, limit, timeout, no tests) give `The tests could not run, so nothing was proposed: <reason>`. A run that could not happen now (converter busy) gives `The tests could not run right now (<reason>); propose again.`

## Review Focus

1. **A test that hangs, spins or allocates without bound** (`await new Promise(() => {})`, `for (;;) {}`, an array bomb). The proposal is refused with a reason naming the time or memory limit within `TEST_RUN_TIMEOUT`. The agent runtime keeps answering meanwhile, and no notice is added. *Task 5: `hanging_tests_fail_within_the_cap`, `spinning_and_heap_bomb_tests_fail`; Task 3: `agent_stays_responsive_while_sandbox_spins`.*
2. **A test, or extension code under test, reaches for the real device or network:** `fetch`, an unmocked `pidroid:*` instance of another name, `globalThis.__host`, or `import "agent"`. Nothing leaves the sandbox: fetch rejects `fetch is unavailable`, the imports are refused, and the audit log gains no row. *Task 5: `tests_hold_no_capabilities`.*
3. **PiDroid updates while a conversation is mid-turn on a tool of an extension that now waits for its re-test.** `resume()` returns without waiting for the sandbox. The pending call ends with the Harness's `unavailable` result rather than hanging. After the re-test passes, the next call works. *Task 7: `resume_is_not_blocked_by_retests`.*
4. **The agent proposes two extensions in one answer** (parallel tool calls). Both suites run, one after the other (one permit), and both cards appear. *Task 6: `parallel_proposals_both_get_cards`.*
5. **The process dies during the re-test pass.** No stamp was written, so the next start re-tests that version again, and it is never loaded untested. *Task 7: `interrupted_retest_runs_again`.*

---

## File structure

**`core/pidroid-core/src/`:**

| Path | Change |
|---|---|
| `runtime/sandbox.rs` (new) | `SandboxRuntime`, `SandboxJob`, `SandboxLimits`, `SandboxError`, `QuickJsSandbox` |
| `runtime/{mod,actor}.rs` | re-exports; `RuntimeHandle::spawn_named` (thread name) |
| `ext/tests.rs` (new) | `ExtTests`, `TestReport`, `TestError` |
| `ext/loader.rs` | `ExtModules::sandbox()`, `add_test`, mock and test-spec modules, `api_stamp()` |
| `ext/transpile.rs` | bounded Timeout/Crash retry |
| `ext/proposal.rs` | tests before staging; the previous-files note; `propose` takes the report |
| `ext/store.rs`, `policy/schema.rs` | `tests_stamp` columns, v5 |
| `agent.rs` | stale versions skipped at load; the re-test pass; `activate` re-tests; blocked-task notice; `debug_ext_load_timeout` |
| `policy/mod.rs`, `ui/{inbox,app}.rs`, `ui/api/{mod,types}.rs` | `TasksBlocked`, `App::stop_blocked_tasks` |
| `jni/debug.rs` | op `extTests` |

**runtime-js:**
- `src/ext-test.ts` (new: the runner, `vi`, mocks, `testModules`);
- `src/expect.ts` (new: `equals`, `matches`, `show` moved out of `conformance.ts`);
- `src/entry.ts`, `src/harness-adapter.ts` (`blockedTasks`, `abortBlockedTasks`);
- `build.mjs` (import map `test` section and `stamp`);
- `package.json` (1.7.0);
- `agent-docs/docs/extensions.md`, `agent-docs/examples/extensions/ask-before-sharing/test.ts`.

**ui:** `lib/trusted/notice_card.dart`, `lib/gateway/{gateway,rust_gateway}.dart`, `test/fake_gateway.dart`, `test/extension_card_test.dart` (copy), `test/notice_card_test.dart`.

**Android and scripts:** `ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt`, `ui/android/README.md`, `scripts/test.sh`.

---

### Task 1: Bounded converter retries; the release core checked for oxc strings

2a follow-ups: "Bound the converter retries" and "scripts/test.sh: add `oxc_[a-z_]+-[0-9.]+/src`".

**Files:**
- Modify: `core/pidroid-core/src/ext/transpile.rs` (`TranspileCache::get`), `scripts/test.sh` (the `decoders` string grep, ~L129)
- Test: `core/pidroid-core/tests/ext_transpile.rs`, `core/pidroid-core/tests/ext_loader.rs`

**Interfaces:**
- Consumes: `TranspileError::{Refused, Unavailable { message, busy }}`, `BUSY_RETRY_PAUSE`, the test converters `Failing` (`ext_transpile.rs`) and `Flaky::new(error, fails)` (`ext_loader.rs`).
- Produces: `TranspileCache::get` asks again at once after an `Unavailable { busy: false, .. }`. A second `Unavailable { busy: false, message }` becomes `Refused(format!("{message} (twice in a row)"))`. Busy keeps its one retry after 500 ms. A busy answer followed by a timeout counts as one timeout (no third call).

- [ ] **Step 1: Write the failing tests.**
  - `ext_transpile.rs`:
    - `timeout_twice_is_refused`: a converter that always times out. `get` is `Err(Refused(m))` with `m` ending `transpiling took too long (twice in a row)`, and the converter was called exactly 2 times.
    - `crash_once_is_retried`: a converter that crashes once and then works. `get` is `Ok`, with 2 calls.
  - `ext_loader.rs`:
    - Replace `transient_converter_failure_keeps_the_version_active` with `converter_failing_once_keeps_the_version`: for each of `Busy` and `Timeout` and `Crashed`, `Flaky::new(e, 1)`. Greeter loads at the first start, with no notice.
    - `converter_failing_twice_turns_off`: `Flaky::new(Crashed, usize::MAX)`. `assert_turned_off(&agent, "greeter", "it failed to load: index.ts: the transpiler stopped")`; the load error ends `(twice in a row)`; one `ExtensionFailed` notice. A second start with a working converter does not load it (it is off; the user turns it on).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test ext_transpile --test ext_loader`. Expected: FAIL.
- [ ] **Step 3: Implement the retry** in `TranspileCache::get`, and extend `scripts/test.sh`'s release-core string regex to `'(html2text|image|zune-jpeg|zune-core|png|image-webp|gif|fdeflate)-[0-9]+\.[0-9]+\.[0-9]+/src|oxc_[a-z_]+-[0-9.]+/src'`. Its comment keeps "the release library is checked for the crates' strings".
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS, including the Android check: no oxc string in the release `libpidroid_core.so`, while the existing positive check still finds `oxc_parser-…/src` in `libpidroid_convert.so`.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/ext/transpile.rs core/pidroid-core/tests/ext_transpile.rs core/pidroid-core/tests/ext_loader.rs scripts/test.sh && git commit -m "fix(core): a file that times out or crashes the converter twice in a row is refused; release core checked for oxc strings"`.

### Task 2: The 2a tests owed (load timeout, self-importing await, revoked read, `toolViewError`) and the previous-files note

2a follow-ups: tests for `EXT_LOAD_TIMEOUT` and a self-importing top-level await; a revoked read blocks proposals; the JS `toolViewError` path; the `ext/proposal.rs` ~110–119 I/O comment.

**Files:**
- Modify: `core/pidroid-core/src/agent.rs` (`AgentConfig::debug_ext_load_timeout`, test-hooks; `load_version` uses it), `core/pidroid-core/src/ext/proposal.rs` (`card`: comment and note)
- Test: `core/pidroid-core/tests/ext_loader.rs`, `core/pidroid-core/tests/ext_propose.rs`, `runtime-js/test/extension-install.test.mjs` (new)

**Interfaces:**
- Consumes: `load_version`, `Loaded::TimedOut`, `TOO_MUCH_LOADING`, `GrantAdmin::set(GrantSpec { capability, target: Target::Any, mode: Mode::Deny, scope })`, `toolViewError` (`src/builtins/extension-install/index.ts`).
- Produces:

```rust
// AgentConfig, test-hooks only: the load timeout instead of EXT_LOAD_TIMEOUT (30 s).
#[cfg(feature = "test-hooks")] pub debug_ext_load_timeout: Option<Duration>,
// proposal.rs: when the active version's files cannot be checked, `diff` starts with the line
pub const PREVIOUS_UNREADABLE: &str = "(The files of <previous> could not be read, so every file shows as new.)";
// (<previous> replaced by the version). A PinMismatch shows the same line with "no longer match what was installed".
```

- [ ] **Step 1: Write the failing tests.**
  - `ext_loader.rs`, each with `debug_ext_load_timeout: Some(2 s)`:
    - `pending_top_level_await_is_turned_off`: fixture `index.ts` ends `await new Promise(() => {});`, with greeter installed too. Start completes, with one runtime restart. The fixture is off with `TOO_MUCH_LOADING`, greeter is loaded, and a second start does not restart the runtime (`debug_boots` +1 only).
    - `self_importing_top_level_await_is_turned_off`: `index.ts` is `import "./b.ts"; export …`, and `b.ts` is `await import("./index.ts");` (the cycle waits on itself). The assertions are the same as above.
  - `ext_propose.rs`:
    - `revoked_read_blocks_proposals`: after `agent.grants().set(fs:/workspace:read, Any, Deny, Always)`, the `propose_extension` result is an error containing `CapabilityDenied`, `UiInbox.extensions` is empty, and no staging directory exists.
    - `bad_tool_view_is_a_tool_error`: a draft whose `toolViews.greet.components` names component `Rocket`. The result contains `pidroid.toolViews.greet: invalid view components`, and no card is made.
    - `previous_unreadable_shows_every_file_as_new`: greeter 1.0.0 active, with its version directory made unreadable (mode 000, restored after). Proposing 1.0.1 gives a card whose `diff` starts with `PREVIOUS_UNREADABLE` for `1.0.0`.
  - `extension-install.test.mjs` (bundled like `extensions.test.mjs`): `toolViewError` is `undefined` for valid views, for `package.json` text that does not parse, and for missing `toolViews`. For an unknown component it starts `pidroid.toolViews.share_file: invalid view components`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && node --test test/extension-install.test.mjs && cd ../core && cargo test -p pidroid-core --features test-hooks --test ext_loader --test ext_propose`. Expected: the new load-timeout tests do not compile (no hook), and `previous_unreadable…` FAILS. The revoked-read and tool-view tests may already pass: they pin 2a behaviour.
- [ ] **Step 3: Implement it.** Add the hook. In `card`, replace the comment at ~L110–119 with what happens (the pin check fails with a mismatch or with an I/O error, and either way there is no diff base), and prepend the note.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/agent.rs core/pidroid-core/src/ext/proposal.rs core/pidroid-core/tests/ext_loader.rs core/pidroid-core/tests/ext_propose.rs runtime-js/test/extension-install.test.mjs && git commit -m "test: extension load timeout, self-importing await, revoked read, tool view errors; card says when previous files are unreadable"`.

### Task 3: `SandboxRuntime`

**Files:**
- Create: `core/pidroid-core/src/runtime/sandbox.rs`
- Modify: `runtime/mod.rs` (module, re-exports), `runtime/actor.rs` (`RuntimeHandle::spawn_named`; `spawn_with_modules` calls it with `"pidroid-js"`)
- Test: `core/pidroid-core/tests/sandbox.rs` (`[[test]]`, test-hooks)

**Interfaces:**
- Consumes: `RuntimeHandle::spawn_with_modules`, `RuntimeLimits`, `HostTable`, `ModuleSource`, `Message`, `crate::agent::BUNDLE_BYTECODE`, `RuntimeError`.
- Produces:

```rust
pub const SANDBOX_HEAP_BYTES: usize = 128 << 20;
pub const SANDBOX_WALL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxLimits { pub runtime: RuntimeLimits, pub wall: Duration }
impl Default for SandboxLimits { /* heap SANDBOX_HEAP_BYTES, cpu_slice 2 s, trusted_load_slice 20 s, wall SANDBOX_WALL */ }

/// One job: a fresh engine with exactly `host`, its imports from `modules`; optionally the
/// embedded bundle loaded as `agent` first; then `module` loaded and `export` called with `args`.
pub struct SandboxJob {
    pub host: HostTable, pub modules: Arc<dyn ModuleSource>, pub load_bundle: bool,
    pub module: String, pub export: String, pub args: Message, pub limits: SandboxLimits,
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxError {
    #[error("used too much time or memory")] Limit,          // CpuBudgetExceeded / HeapExhausted / Poisoned
    #[error("did not finish within {0} s")] TimedOut(u64),   // wall
    #[error("{0}")] Js(String),                              // load or call error text
    #[error("the sandbox could not start: {0}")] Start(String),
}
#[async_trait::async_trait]
pub trait SandboxRuntime: Send + Sync {
    /// Runs `job` on a thread of its own and stops its engine before returning, whatever the outcome.
    async fn run(&self, job: SandboxJob) -> Result<Message, SandboxError>;
}
#[derive(Debug, Default, Clone, Copy)]
pub struct QuickJsSandbox;   // engines named "pidroid-sandbox"
impl RuntimeHandle { pub fn spawn_named(thread: &str, limits: RuntimeLimits, host: HostTable, modules: Arc<dyn ModuleSource>) -> Result<Self, RuntimeError>; }
```

- [ ] **Step 1: Write the failing tests** (`tests/sandbox.rs`, with a `MapModules` source as in `runtime_basic.rs`):
  - `runs_one_module_and_returns`: module `m` exports `main = (a) => a + 1`. A job with `args [41]` returns `42`.
  - `bundle_is_the_real_durable`: with `load_bundle: true`, module `m` is `import { virtualModules } from "agent"; export const main = () => typeof virtualModules["@earendil-works/pi-durable"].MemoryStorage;` and gives `"function"`. Its `MapModules` resolves `("m", "agent")`.
  - `sandbox_has_no_host_functions`: with an empty host and `load_bundle: true`, `typeof globalThis.__host` is `"undefined"`, and `await fetch("https://example.com")` rejects with a message containing `fetch is unavailable`.
  - `runs_on_its_own_thread_with_only_its_host`: a job host table with one function `probe`, which records `std::thread::current().name()`. The recorded name is `pidroid-sandbox`, and a second job without `probe` sees `typeof globalThis.__host.probe === "undefined"` (each job gets a fresh engine).
  - `cpu_and_heap_limits`: `for (;;) {}` gives `Err(Limit)`; `const a = []; for (;;) a.push(new Array(1e6))` with heap 32 MiB gives `Err(Limit)`.
  - `wall_timeout`: `main = () => new Promise(() => {})` with `wall` 1 s gives `Err(TimedOut(1))` within 2 s, and the engine thread has exited (a `Drop` probe in the host fn's captured state fires).
  - `agent_stays_responsive_while_sandbox_spins` (Review Focus 1): while a job spins (`cpu_slice` 3 s), an `Agent`'s `debug_eval("1 + 1")` answers in under 500 ms.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test sandbox`. Expected: FAIL (no module).
- [ ] **Step 3: Implement `QuickJsSandbox::run`** in this order:
  1. `spawn_named("pidroid-sandbox", …)` on a blocking thread;
  2. under `tokio::time::timeout(job.limits.wall, …)`: `load_bytecode("agent", BUNDLE_BYTECODE, Trust::Bundled)` when `load_bundle`, then `load_module(module, modules.load(module)?, Trust::Untrusted)`, then `call`;
  3. always `shutdown()`.

  Map `CpuBudgetExceeded`, `HeapExhausted` and `Poisoned` to `Limit`, and `Js(e)` to `Js(e)`. Each job is one engine with no state shared between jobs. Comment the 2c mapping in the module doc: pi-codemode `dist/runtime/remote.d.ts` "one RPC call per execution", with `exchange` as a job host function.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/runtime core/pidroid-core/tests/sandbox.rs core/pidroid-core/Cargo.toml && git commit -m "feat(core): SandboxRuntime: one capability-free QuickJS engine per job on its own thread"`.

### Task 4: The test runner, mocks and test-only modules in the bundle

**Files:**
- Create: `runtime-js/src/ext-test.ts`, `runtime-js/src/expect.ts`
- Modify:
  - `runtime-js/src/conformance.ts` (imports `equals`, `matches`, `show` from `expect.ts`);
  - `runtime-js/src/entry.ts` (exports `testModules`, `pidroidMock`, `runTests`);
  - `runtime-js/build.mjs` (import map gains `test` and `stamp`; `TEST_SPECS`, `VITEST_EXPORTS`).
- Test: `runtime-js/test/ext-test.test.mjs` (new), `runtime-js/test/extensions.test.mjs` (map and stamp)

**Interfaces:**
- Consumes: the 2a `virtualModules` and `PIDROID_MODULES`; pi-ai `./models` and `./providers/faux`.
- Produces:

```ts
// src/ext-test.ts
export const VITEST_EXPORTS = ["describe", "it", "test", "beforeEach", "afterEach", "expect", "vi"] as const;
export const testModules: Record<string, object>;   // "vitest", "@earendil-works/pi-ai/models", "@earendil-works/pi-ai/providers/faux"
export function pidroidMock(module: "surface" | "device", ext: string): object;   // one instance per (module, ext); keys = PIDROID_MODULES[module]
export async function runTests(): Promise<{ passed: string[]; failed: { name: string; error: string }[] }>;
// Case names: "<describe> > <it>" (vitest's separator). Cases run in registration order; each is raced
// against its timeout (5000 ms default; the error is "timed out after <ms> ms"); beforeEach/afterEach
// of enclosing describes run around it; a throwing afterEach fails the case.
// vi.fn(impl?): callable; .mock.calls: unknown[][]; .mockImplementation(f); .mockResolvedValue(v); .mockRejectedValue(e); .mockReset()
```

```text
dist/import-map.json: { "virtual": {…}, "pidroid": {…}, "test": { "<spec>": [names] }, "stamp": "<Caps and values>" }
```

- [ ] **Step 1: Write the failing tests** (`ext-test.test.mjs`, which bundles `src/ext-test.ts` like `extensions.test.mjs` and gets fresh module state for each case):
  - `runs_cases_in_order_with_names`: `describe("a", () => { it("x", …); it("y", …) })` with `it("z", …)` after it gives `passed == ["a > x", "a > y", "z"]`.
  - `failures_carry_the_message`: `expect(1).toBe(2)` fails `a > x` with an error containing `expected 1 to be 2`. A thrown `Error("boom")` gives `boom`.
  - `timeout_fails_the_case`: `it("slow", () => new Promise(() => {}), 50)` fails with `timed out after 50 ms`, and the next case still runs.
  - `matchers`: one assertion per matcher in the Test API table, passing and with `.not`. `await expect(Promise.reject(new Error("no"))).rejects.toThrow("no")` passes.
  - `hooks_run_around_each_case`: a `beforeEach` counter is 2 after two cases. A throwing `afterEach` fails its case.
  - `mocks_are_spies_shared_per_extension`: `pidroidMock("device", "x")` returns the same object twice, with `ext == "x"`. `share({path:"/a"})` resolves `{shown:"sheet"}` and records the call in `.mock.calls`. `mockResolvedValue({shown:"notification"})` changes the next result. `pidroidMock("surface", "x").update(...)` resolves `{updated: 0}`.
  - `no_cases_is_reported`: `runTests()` with nothing registered gives `{passed: [], failed: []}` (Rust turns that into "registered no tests").
  - `extensions.test.mjs` `import_map_test_section_and_stamp`:
    - `test.vitest` equals `VITEST_EXPORTS`;
    - the two pi-ai specs list exactly `Object.keys(await import(spec))` (identifiers, no `default`);
    - `stamp` starts `@earendil-works/pi-durable@<installed version> ` and ends `map:` plus 12 hex digits;
    - the bundle's `testModules` keys equal the `test` section's.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && node --test test/ext-test.test.mjs test/extensions.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - Move the equality helpers to `expect.ts` unchanged (the conformance suites must still pass).
  - The matcher messages follow `conformance.ts`'s `expected <actual> to …` wording.
  - `build.mjs` computes the stamp from each package's installed `package.json` version.
- [ ] **Step 4: Verify.** Run `cd runtime-js && npm run typecheck && npm test && cd .. && scripts/test.sh`. Expected: PASS, with the storage and env conformance tests unchanged.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/ext-test.ts runtime-js/src/expect.ts runtime-js/src/conformance.ts runtime-js/src/entry.ts runtime-js/build.mjs runtime-js/test/ext-test.test.mjs runtime-js/test/extensions.test.mjs && git commit -m "feat(runtime-js): vitest-shaped test runner, pidroid:* mocks and test-only modules for the sandbox"`.

### Task 5: Extension tests in the sandbox, and the reference suite

**Files:**
- Create: `core/pidroid-core/src/ext/tests.rs`
- Modify:
  - `ext/loader.rs` (`ImportMap` gains `test` and `stamp`; `ExtModules::sandbox`, `add_test`; `api_stamp()`);
  - `ext/mod.rs` (re-exports);
  - `agent.rs` (`Settings::tests: Arc<ExtTests>`; `Agent::extension_tests()`);
  - `runtime-js/agent-docs/examples/extensions/ask-before-sharing/test.ts` (the reference suite).
- Test: `core/pidroid-core/tests/ext_tests.rs` (`[[test]]`, test-hooks), fixtures under `tests/fixtures/ext/`

**Interfaces:**
- Consumes: `SandboxRuntime`, `SandboxJob`, `SandboxLimits` (Task 3); `prepare`, `Prepared`, `TranspileCache`, `Snapshot::manifest` (2a); the bundle exports `runTests`, `pidroidMock` and `testModules`, and the `test` section (Task 4).
- Produces:

```rust
// ext/loader.rs
pub fn api_stamp() -> &'static str;                  // import-map.json "stamp"; "" if missing (then every version is stale)
impl ExtModules {
    /// The module source of one sandbox test run: like `new()`, plus the test specs; `pidroid:<m>@<name>` is
    /// `import { pidroidMock } from "agent"; export const { <keys> } = pidroidMock("<m>", "<name>");`
    pub fn sandbox() -> Self;
    /// Adds `p` and returns `test:<name>@<version>`, a generated module
    /// `import { runTests } from "agent"; import "ext:<key>/<test>"; export function run() { return runTests(); }`.
    /// Err if `test` is not a .ts, .js or .mjs file of `p`.
    pub fn add_test(&self, p: Prepared, test: &str) -> Result<String, String>;
}
// Resolver additions, sandbox only: from `ext:X@V/…`, a `test` spec -> itself; from `test:X@V`, `agent` and
// `ext:X@V/<test>`; a test spec module imports only `agent`. `new()` (the agent runtime) refuses every test spec
// with the 2a "unknown import" text.

// ext/tests.rs
pub const TEST_RUN_TIMEOUT: Duration = Duration::from_secs(30);
pub struct TestReport { pub passed: Vec<String>, pub failed: Vec<(String, String)>, pub ms: u64 }
impl TestReport {
    pub fn ok(&self) -> bool;                       // failed is empty and passed is not
    pub fn card_text(&self) -> String;              // "passed: 3 tests in 1.2 s" (Card and tool copy)
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TestError {
    /// The extension's own fault: "its tests failed to load: <e>", "its tests used too much time or memory",
    /// "its tests did not finish within 30 s", "its test file registered no tests", or a refused transpile.
    #[error("{0}")] Failed(String),
    /// Not its fault this time (converter busy, files unreadable): try again later.
    #[error("{0}")] Unavailable(String),
}
pub struct ExtTests { /* sandbox: Arc<dyn SandboxRuntime>, cache: Arc<TranspileCache>, one: Semaphore(1), limits */ }
impl ExtTests {
    pub fn new(sandbox: Arc<dyn SandboxRuntime>, cache: Arc<TranspileCache>) -> Self;
    #[cfg(feature = "test-hooks")] pub fn with_limits(self, limits: SandboxLimits) -> Self;
    #[cfg(feature = "test-hooks")] pub fn debug_hold(&self, gate: Option<crate::agent::BootGate>);   // each run waits at its start
    /// Transpiles `snap` (blocking thread), then runs its `pidroid.test` entry in a fresh sandbox (empty host,
    /// bundle loaded), one run at a time. Ok even when cases failed (see `ok`).
    pub async fn run(&self, snap: &Snapshot) -> Result<TestReport, TestError>;
}
impl Agent { pub fn extension_tests(&self) -> &Arc<ExtTests>; }
```

- [ ] **Step 1: Write the failing tests** (`ext_tests.rs`; each builds an `ExtTests` over `QuickJsSandbox` and a temporary `TranspileCache` with the real converter).
  - The reference suite, `ask-before-sharing/test.ts`, in upstream's style. It builds `Harness.open(new MemoryStorage(), { models, registry }, BACKGROUND_CONTEXT)` with `registry.install(AskBeforeSharing)`, plus a faux provider.
    - `shares the path the model names`: the faux model calls `share_file {path: "/files/report.pdf"}`, then answers `Done.` The `share` mock was called once with `{ path: "/files/report.pdf" }`, and the tool result text is `Share sheet for /files/report.pdf shown on screen.`
    - `refuses a relative path`: `{path: "report.pdf"}` gives an error result `path must be absolute`, and `share` is not called.
  - `reference_suite_passes_within_ten_seconds`: running the shipped example gives `ok()` with `passed == ["share_file > shares the path the model names", "share_file > refuses a relative path"]` and `ms < 10_000`; the time is printed.
  - `failing_case_is_named`: fixture `greeter-badtest`, whose test expects `Hi`. `ok()` is false, and `failed[0] == ("greet > says hello", <contains "expected \"Hello, Ada!\" to be \"Hi\"">)`.
  - `load_errors_and_empty_suites_fail`, one case each:
    - a test file that throws at top level gives `Failed("its tests failed to load: …")`;
    - a test file that imports `left-pad` gives `Failed` naming `unknown import left-pad`;
    - an empty test file gives `Failed("its test file registered no tests")`;
    - a `pidroid.test` that names `README.md` gives `Failed` naming the file.
  - `hanging_tests_fail_within_the_cap` (Review Focus 1): with `with_limits(wall 3 s)`:
    - top-level `await new Promise(() => {})` gives `Failed("its tests did not finish within 3 s")` in under 5 s;
    - a case that never settles fails only that case (`timed out after 5000 ms`).
  - `spinning_and_heap_bomb_tests_fail`: `for (;;) {}` in a case, and an array bomb, each give `Failed("its tests used too much time or memory")`.
  - `tests_hold_no_capabilities` (Review Focus 2): a test that tries each of these:
    - `fetch("https://example.com")`, which rejects `fetch is unavailable`;
    - `import("agent")`, which is refused;
    - `typeof globalThis.__host`, which is `"undefined"`;
    - the real-looking `pidroid:device` `share` (the mock), which does not reach `Device`.

    It passes all four assertions. A `RecordingDevice` saw no call, and `audit_tail` is unchanged.
  - `extension_and_test_share_mocks`: the extension's tool calls `notify`, and its test reads `notify.mock.calls.length == 1` through its own `import { notify } from "pidroid:device"`.
  - `test_specs_are_sandbox_only`: an installed extension whose entry imports `vitest` fails to load in the agent runtime with `unknown import vitest`.
  - `one_run_at_a_time`: two concurrent `run`s with `debug_hold`. The second starts only after the first finished (start and end times ordered).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test ext_tests`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `run` maps the outcomes: `prepare`'s `Refused` to `Failed(failed_to_load-style text)`; its `Unavailable` and a pin/read error to `Unavailable`; `SandboxError::Limit`, `TimedOut` and `Js` to the `Failed` texts above.
  - `Settings` builds `ExtTests::new(Arc::new(QuickJsSandbox), settings.transpile.clone())`.
  - Rewrite the example `test.ts`. Its comment says how to run it with vitest on a desktop Pi Durable host too, apart from the `pidroid:*` mock.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS (`resources.rs` `example_draft_shipped` still parses the manifest).
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/ext core/pidroid-core/src/agent.rs core/pidroid-core/tests/ext_tests.rs core/pidroid-core/tests/fixtures/ext runtime-js/agent-docs/examples && git commit -m "feat(core): extension tests run in the sandbox against the real bundled Durable with mocked pidroid modules"`.

### Task 6: Tests before the card; `policy.db` v5; the authoring-loop test; agent docs

**Files:**
- Modify:
  - core:
    - `policy/schema.rs` (v5: `extensions.tests_stamp TEXT`, `ext_proposals.tests_stamp TEXT NOT NULL`);
    - `ext/store.rs` (`stage` takes the stamp; `install` copies it; `set_tests_stamp`; `ExtensionVersion::tests_stamp`);
    - `ext/proposal.rs` (`host_fn` takes `Arc<ExtTests>`; `propose(store, snap, report)`; `TESTS_NOT_RUN` removed);
    - `agent.rs` (passes `tests` to `proposal::host_fn`);
  - runtime-js: `agent-docs/docs/extensions.md` (top note, a "Testing" section, `pidroid.test` row), `agent-docs/docs/how-pi-works.md` (the install paragraph mentions tests);
  - ui: `ui/test/extension_card_test.dart` and its golden (the `tests` value `passed: 2 tests in 1.4 s`).
- Test: `tests/ext_propose.rs`, `tests/ext_store.rs`, `tests/policy.rs`, `tests/export.rs`, `runtime-js/test/agent-docs.test.mjs`

**Interfaces:**
- Consumes: `ExtTests::run`, `TestReport::{ok, card_text}`, `api_stamp()` (Task 5).
- Produces:

```rust
pub fn propose(store: &ExtensionStore, snap: &Snapshot, report: &TestReport) -> Result<(String, ProposalCard), String>;  // card.tests = report.card_text()
impl ExtensionStore {
    pub fn stage(&self, snap: &Snapshot, card_json: &str, tests_stamp: &str) -> Result<String, ExtError>;
    pub fn set_tests_stamp(&self, name: &str, version: &str, stamp: &str) -> Result<(), ExtError>;
}
pub struct ExtensionVersion { /* 2a fields */ pub tests_stamp: Option<String> }   // None: never passed
// ext_propose: resolve + read_draft (blocking) -> tests.run(&snap).await -> on Ok(ok report) propose(); otherwise the
// tool texts of "Card and tool copy". The stamp staged is api_stamp() at the time of the run.
```

- [ ] **Step 1: Write the failing tests.**
  - `ext_propose.rs`:
    - Update `proposal_card_shows_the_snapshot`: `card.tests` matches `^passed: 1 test in \d+\.\d s$` (the greeter fixture gains a one-case `test.ts`).
    - `authoring_loop_draft_to_enabled` (spec §10 target "extension without rebuild"). The scripted model writes `package.json`, `index.ts` and a passing `test.ts` under `/workspace/ext-drafts/greeter` with `write` calls, then calls `propose_extension`. The card shows `passed: …`. `answer_extension_proposal(id, true)`, and the next turn's `greet` returns `Hello, Ada!`. All of it happens in one running `App`, with no restart (`debug_boots` unchanged).
    - `failing_tests_make_no_card`: the draft's test fails. The tool result starts `The tests failed (1 of 1), so nothing was proposed:` and names the case; there is no card and no staging directory.
    - `tests_that_cannot_load_make_no_card`: the result starts `The tests could not run, so nothing was proposed: its tests failed to load:`.
    - `parallel_proposals_both_get_cards` (Review Focus 4): one answer with two `propose_extension` calls (`greeter`, `notifier`). Both cards exist, each with `passed: …`.
    - `install_records_the_stamp`: after install, `versions()` shows `tests_stamp == Some(api_stamp())`.
  - `ext_store.rs` `stamp_survives_install`: `stage(…, "s1")`, then `install`, gives `tests_stamp == Some("s1")`; `set_tests_stamp` changes it.
  - `policy.rs` `version_4_refused`: a v4 database is refused with the "delete the data directory" text. Remove `version_3_refused`, which this subsumes.
  - `export.rs` `restore_keeps_stamps`: export and restore keep `tests_stamp`, and an archive holding a v4 `policy.db` is refused.
  - `agent-docs.test.mjs` `extensions_doc_describes_tests`:
    - the doc's "Testing" section names every export in the import map's `test` section;
    - it states the 5,000 ms per-test and 30 s per-run limits;
    - it contains no `not run` and no `comes later`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm test && cd ../core && cargo test -p pidroid-core --features test-hooks --test ext_propose --test ext_store --test policy --test export`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `ext_propose` holds no lock while the sandbox runs.
  - Docs: the top note says tests run in a sandbox before the card, and a failing suite means no card. "Testing" gives the Test API table, the reference test as the example, "no files, network or device: `pidroid:*` are mocks", the limits, and when tests run again (after PiDroid updates, before an older version is turned on; a failure then turns the extension off).
  - Regenerate the golden with `flutter test --update-goldens test/extension_card_test.dart`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js/agent-docs runtime-js/test/agent-docs.test.mjs ui/test/extension_card_test.dart ui/test/goldens && git commit -m "feat: proposals run the extension's tests in the sandbox; the card shows the result (policy.db v5)"`.

### Task 7: Re-tests when the bundled packages change

**Files:**
- Modify: `core/pidroid-core/src/agent.rs`:
  - `load_extensions` skips versions whose `tests_stamp != Some(api_stamp())` and lists them;
  - a re-test pass is spawned by `Agent::start` after the first boot;
  - `activate` re-tests a stale version;
  - `Agent::debug_retests_done()`.
- Test: `core/pidroid-core/tests/ext_retest.rs` (`[[test]]`, test-hooks)

**Interfaces:**
- Consumes: `ExtTests::run`, `ExtTests::debug_hold`, `ExtensionStore::{active, verify, set_tests_stamp}`, `turn_off`, `load_version`, `Settings::activation`, `failed_to_load`.
- Produces:

```rust
/// Reason of a version turned off by a failed re-test (Notices table).
const RETEST_FAILED: &str = "its tests failed after PiDroid was updated";   // + ": <case>: <error>" or ": <TestError text>"
impl Agent {
    /// Test-only: resolves once the re-test pass this agent started has finished.
    #[cfg(feature = "test-hooks")] pub async fn debug_retests_done(&self);
}
// Re-test pass (one per Agent::start, a tokio task holding Weak<Settings>/Weak<parts>): for each stale active
// version in install order, under `activation`: verify -> ExtTests::run ->
//   ok:           set_tests_stamp(api_stamp()), then the hot-load path of `activate` (load_version under parts.read())
//   test failure: turn_off(v, RETEST_FAILED + detail) (ExtensionFailed notice)
//   Unavailable:  nothing (stays active and stale; next start's pass)
//   PinMismatch:  turn_off as 2a
// `activate(name, version)` on a stale version runs the same test first; a failure is
// Err(Extension(Invalid("<name> <version>: its tests failed: …"))) with the load error set, and the version stays inactive.
```

- [ ] **Step 1: Write the failing tests** (`ext_retest.rs`). Rows are made stale with a test hook, `ExtensionStore::debug_set_tests_stamp(name, version, Some("old"))`, which stands for "PiDroid was updated".
  - `stale_version_is_retested_then_loaded`: greeter is stale. After `start` and `debug_retests_done()`, greeter is loaded, its stamp is `api_stamp()`, `greet` answers, and there are no notices.
  - `resume_is_not_blocked_by_retests` (Review Focus 3): with `debug_hold` on the sandbox, `start` and then `resume()` return while the run is held. A conversation whose scripted turn calls `greet` ends that call with the Harness's unavailable result (no hang). After release, `debug_retests_done()`, and a new turn's `greet` works.
  - `failing_retest_turns_off_with_notice`: a stale `greeter-badtest`. After the pass it is inactive, with load error `its tests failed after PiDroid was updated: greet > says hello: expected …` and one `ExtensionFailed` notice with that body (`ui/inbox.rs` `notice_text`). Other extensions load.
  - `unavailable_retest_stays_stale`: `Flaky::new(Busy, usize::MAX)` converter. The version stays active, stale and not loaded, with no notice. At the next start, with a working converter, it loads.
  - `interrupted_retest_runs_again` (Review Focus 5): hold the run, then `close()` the agent. The stamp is still `old`. The next start's pass re-tests it (a hook counts sandbox runs: 1) and loads it.
  - `rollback_retests_an_old_version`: greeter 1.0.0 (stale, its test now failing) and 1.0.1 active. `set_extension_active("greeter", Some("1.0.0"))` is an error containing `its tests failed`, and 1.0.1 stays active. A stale 1.0.0 whose tests pass activates, and its stamp is set.
  - `fresh_versions_load_at_boot`: a version whose stamp is current loads during `start`, before the pass, with no sandbox run.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test ext_retest`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - The pass is spawned after `Agent::start`'s first `build_parts`, never inside `build_parts`, so a runtime restart does not start a second pass. A version re-tested and loaded before a restart has its stamp, so the rebuild loads it normally.
  - `known` gains the name only once it is loaded.
  - Log one line per re-test with its time.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS (2a's `ext_loader` and `ext_propose` tests install current-stamp rows: their `install` helper sets `api_stamp()`).
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src core/pidroid-core/tests && git commit -m "feat(core): installed extensions are re-tested after the bundled packages change; failures are turned off"`.

### Task 8: Blocked tasks of a turned-off extension (P21)

**Files:**
- Modify:
  - runtime-js: `src/harness-adapter.ts` (exports `blockedTasks`, `abortBlockedTasks`);
  - core: `agent.rs` (`refresh_blocked_notice`, `Agent::stop_blocked_tasks`), `policy/mod.rs` (`NoticeKind::TasksBlocked`), `ui/inbox.rs` (copy), `ui/app.rs` (`App::stop_blocked_tasks`), `ui/api/{mod,types}.rs` (frb; `UiNotice.kind` doc);
  - ui: `lib/trusted/notice_card.dart` (**Stop them**), `lib/gateway/{gateway,rust_gateway}.dart`, `test/fake_gateway.dart`.
- Test: `core/pidroid-core/tests/ext_blocked.rs` (`[[test]]`, test-hooks), fixture `tests/fixtures/ext/sleeper/`, `ui/test/notice_card_test.dart`

**Interfaces:**
- Consumes: upstream `harness.inspect(ctx)` (`TaskInspection.state.kind === "blocked"`, `reason === "missing_task"`) and `harness.abortTask(id, ctx)` (1.7.0 `dist/harness/types.d.ts` L825–828, L942, L951); `Agent::deactivate`, `turn_off`; the end of the re-test pass (Task 7).
- Produces:

```ts
export async function blockedTasks(): Promise<number>;        // live tasks blocked with reason "missing_task"
export async function abortBlockedTasks(): Promise<number>;   // abortTask each; returns how many were marked or ended
```

```rust
impl Agent { pub async fn stop_blocked_tasks(&self) -> Result<u32, AgentError>; }   // trusted UI only
impl App { pub async fn stop_blocked_tasks(&self, notice_id: i64) -> Result<(), AppError>; }  // then dismisses it
/// Counts blocked tasks; with n > 0 and no open TasksBlocked notice, adds one {count: n}; with n == 0, dismisses any.
/// Called at the end of each boot when no version waits for its re-test, at the end of the re-test pass,
/// and after `deactivate` and `turn_off`.
async fn refresh_blocked_notice(settings: &Settings, parts: &Parts);
```

- [ ] **Step 1: Write the failing tests.**
  - `ext_blocked.rs`: fixture `sleeper` defines task kind `sleeper.nap` (`defineTask`), which sleeps 1 s, and a tool `nap` that creates it as a background task and returns.
    - `turning_off_offers_to_stop_blocked_tasks`: the scripted model calls `nap`, then `deactivate("sleeper")`. Within 10 s there is exactly one `TasksBlocked` notice, `{count: 1}`, titled `Tasks are waiting for an extension`.
    - `stop_them_aborts_and_dismisses`: `App::stop_blocked_tasks(id)` leaves `blockedTasks() == 0`, the task terminal (`orphaned`), the notice dismissed, and the conversation able to take a new turn.
    - `turning_on_again_clears_the_notice`: after `set_extension_active("sleeper", Some("1.0.0"))` and a restart, the task runs to its end and the notice is dismissed.
    - `no_notice_while_retest_pending`: a stale `sleeper` with its run held has no `TasksBlocked` notice until the pass ends.
  - `notice_card_test.dart` `tasks_blocked_has_stop_them`: the button calls `stopBlockedTasks(id)` once, and a double tap is ignored.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test ext_blocked && cd ../ui && flutter test test/notice_card_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Regenerate frb (`flutter_rust_bridge_codegen generate`). The notice is one row for all extensions that are off (Owner question 4).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js/src/harness-adapter.ts ui && git commit -m "feat: the Inbox offers to stop tasks blocked on a turned-off extension (P21)"`.

### Task 9: Pi packages to 1.7.0 (the first real exercise)

2a follow-up: "Pi packages to 1.7.0, checking for `Harness.deleteConversations` (earendil-works/pi#11026), then Delete conversation".

**Files:**
- Modify: `runtime-js/package.json` and `package-lock.json` (`@earendil-works/pi-durable`, `pi-ai`, `pi-schema`, `chord`: `1.6.1` → `1.7.0`, exact), `runtime-js/dist/*` (rebuilt and embedded), `runtime-js/src/conformance.ts` comment (`EXEC_CASES` "pi-durable 1.6.1" → "1.7.0" if the case names are unchanged)
- Test: `runtime-js/test/bundle.test.mjs`, `core/pidroid-core/tests/ext_retest.rs`

**Interfaces:**
- Consumes: `api_stamp()`, the re-test pass (Task 7).
- Produces: the pins at 1.7.0, and a stamp naming `@earendil-works/pi-durable@1.7.0`.

- [ ] **Step 1: Write the failing tests.**
  - `bundle.test.mjs` `pi_packages_are_1_7_0`: each of the four installed `package.json` versions is `1.7.0`, and the stamp contains `@earendil-works/pi-durable@1.7.0`.
  - `bundle.test.mjs` `no_conversation_delete_upstream_yet`: `typeof Harness.prototype.deleteConversations === "undefined"` in the installed pi-durable. When this fails (a later upstream release), adopt Delete conversation (2a Task 0 owner decision) in its own plan.
  - `ext_retest.rs` `upgrade_retests_installed_extensions`: a row stamped with the literal 1.6.1 stamp (`@earendil-works/pi-durable@1.6.1 … map:<the 1.6.1 hash>`, copied from the pre-upgrade `dist/import-map.json` into the test) is re-tested at start, then loaded with the new stamp.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && node --test test/bundle.test.mjs`. Expected: FAIL (1.6.1 installed).
- [ ] **Step 3: Implement it.**
  - Bump the pins and run `npm install`.
  - Rebuild `npm run build && npm run build:conformance`, then `npm run typecheck` and `npm run intl-audit`. Chord 1.7.0's breaking changes are in remote contracts only; PiDroid imports `chord/context`, and typecheck confirms it.
  - Record in this plan's "Entry criterion record" section that 1.7.0 has no `deleteConversations`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`, including the storage and env conformance and the `intl` test. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/package.json runtime-js/package-lock.json runtime-js/dist runtime-js/src/conformance.ts runtime-js/test/bundle.test.mjs core/pidroid-core/tests/ext_retest.rs docs/superpowers/plans/2026-12-01-pidroid-v2-phase2b-sandbox-tests.md && git commit -m "build(runtime-js): Pi packages to 1.7.0; installed extensions re-test against it"`.

### Task 10: The entry criterion on the emulator

**Files:**
- Modify:
  - `core/pidroid-core/src/jni/debug.rs` (op `extTests`: runs the shipped example's suite through `Agent::extension_tests()` and returns `{passed, failed, ms}`);
  - `ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` (`ext_tests_in_sandbox` in suite `core`);
  - `ui/android/README.md` (suite `core` list; Pixel checklist item 36);
  - this plan ("Entry criterion record").

**Interfaces:**
- Consumes: `ExtTests::run`, `read_installed` or `read_draft` on `/resources/examples/extensions/ask-before-sharing` (the unpacked resources directory).
- Produces: logcat `PidroidTest` lines `ext_tests_ms=<n> passed=<p> failed=<f>`. **Pass:** `failed == 0`, `passed == 2` and `n < 10000`.

- [ ] **Step 1: Write the failing test.** `ext_tests_in_sandbox` in `SelfTest.kt` calls `DebugNative.debugCall("extTests", "{}")` and asserts the Pass rule. In `jni/debug.rs`'s `#[cfg(test)]`, `ext_tests_op_parses` checks the op's argument parse.
- [ ] **Step 2: Run it and confirm it fails.** Run `scripts/emulator-selftest.sh core` (run.cloud, API 36, through the runcloud CLI per `CLAUDE.md`). Expected: FAIL (`unknown op "extTests"`).
- [ ] **Step 3: Implement it.** Add item 36 to the README's Pixel checklist: "**Extension tests (plan 2b):** `selftest/core` on the Pixel; read `ext_tests_ms` (**Pass:** under 10,000 ms). Then propose the example from the agent (item 35) and check that the card says `passed: 2 tests in …`."
- [ ] **Step 4: Verify.** Run `scripts/emulator-selftest.sh core`. Expected: `SELFTEST DONE` with `failed=0`. Fill in "Entry criterion record" below with the date, the emulator, the `ext_tests_ms` value and the commit. Then run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/jni/debug.rs ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt ui/android/README.md docs/superpowers/plans/2026-12-01-pidroid-v2-phase2b-sandbox-tests.md && git commit -m "test(android): extension tests in the sandbox on the emulator (Phase 2 entry criterion)"`.

---

## Entry criterion record

| Criterion (spec §7.8) | Where | Value | Date, device | Commit |
|---|---|---|---|---|
| Reference suite in the sandbox within 10 s | `selftest/core` `ext_tests_in_sandbox` | `ext_tests_ms=513` (passed=2 failed=0; 524 in `all`) | 2026-12-01, run.cloud emulator, Android 16 (API 36) | 2b7fc1e |
| Same, on the Pixel 10 Pro | Pixel checklist item 36 | owner | owner | — |
| `Harness.deleteConversations` in pi-durable 1.7.0 | Task 9 | absent (`Harness.prototype.deleteConversations` undefined; Delete conversation stays deferred) | 2026-12-01, npm 1.7.0 | df09ee8 |

## Owner questions

Answered by the owner on 2026-12-01: all four as recommended (refuse failing proposals; vitest-style subset; no files in 2b tests; one TasksBlocked notice).

1. **A failing test suite: refuse the proposal, or show it on the card?** Recommended: refuse. The agent gets the failures as its tool error, and the user never sees a card for an extension whose own tests fail. The card then always says `passed: …`. Cost: a wrong or flaky test blocks a proposal until the agent fixes it. The alternative shows `Tests: failed …` and still offers Install, at the cost of a card the user must judge.
2. **The test API: a vitest-shaped module, implemented in PiDroid?** Recommended: yes. Serve `vitest` (`describe`/`it`/`expect`/`vi.fn`, Test API table) with the Jest equality `conformance.ts` already has, about 200 lines in `src/ext-test.ts`. Agents know vitest, upstream's suites are vitest-shaped, and a test without `pidroid:*` also runs under real vitest. Cost: matchers we do not offer fail with `toX is not a function`. Alternatives:
   - 2a's placeholder, a plain `export function run()`: smaller, but every test is hand-written assertions;
   - bundling `@vitest/expect` with `chai`: fuller, but larger, and not verified Node-free on QuickJS.
3. **Files in tests: none in 2b?** Recommended: none. Upstream has no in-memory `ExecutionEnv` (pi-durable 1.7.0 `dist/env`, pi-env 1.7.0), and a temporary VFS root (exploration §4.6) would give the sandbox its first real capability. Cost: an extension whose tools use files can test them only with its own stub env, or not at all.
4. **Blocked tasks: one notice for all extensions that are off?** Recommended: one `TasksBlocked` notice whose **Stop them** stops every task blocked on a missing definition. Cost: with two extensions off, it also stops the other's tasks. Per-extension notices need each version's task kinds stored at load, which means one more column and attribution code.

## Self-review

- **Spec and follow-up coverage:**

  | Item | Task |
  |---|---|
  | `SandboxRuntime`: own thread, heap cap, interrupt, only Rust-installed host functions (§6.3, §7.8, exploration §4.6) | 3 |
  | Tests against the real bundled Durable with mocked `pidroid:*`, in-memory storage (§7.7, §7.8) | 4, 5 |
  | Authoring loop: draft → transpile → test → card with results → snapshot install (§7.10) | 6 |
  | Authoring-loop test (§10 targets) | 6 (`authoring_loop_draft_to_enabled`) |
  | Re-tests on version change; waiting versions unregistered; `resume()` not blocked; failures off with a notice (§7.7) | 7 |
  | Inbox offers to abort a disabled extension's blocked tasks (§7.7; P21) | 8 |
  | Pi packages to 1.7.0, `deleteConversations` checked | 9 |
  | Entry criterion within 10 s on the emulator, recorded for the Pixel (§7.8) | 10 |
  | 2b follow-up: `EXT_LOAD_TIMEOUT` and self-importing await tests | 2 |
  | 2b follow-up: revoked read blocks proposals; JS `toolViewError` | 2 |
  | 2b follow-up: bounded converter retries | 1 |
  | 2b follow-up: `proposal.rs` I/O comment and "previous files unreadable" | 2 |
  | 2b follow-up: release core oxc string grep | 1 |

  Out of scope: codemode (2c), skills (2d), mcp-http (2e), and the post-v1 backlog.
- **Type consistency:**
  - `SandboxRuntime`/`SandboxJob`/`SandboxLimits`/`SandboxError` (Task 3) are used by `ExtTests` (Task 5).
  - `runTests`, `pidroidMock` and `testModules` (Task 4) are named in Task 5's generated modules.
  - `api_stamp()` (Task 5) is used by Tasks 6, 7 and 9.
  - `ExtTests::run` and `TestReport` (Task 5) are used by `propose` (Task 6) and the re-test pass (Task 7).
  - `tests_stamp` (Task 6) is read by Task 7.
  - `debug_hold` (Task 5) is used in Tasks 7 and 8.
  - `refresh_blocked_notice` (Task 8) is called from Task 7's pass end.
- **Review Focus:** each of the five items has its test in the owning task (Tasks 3, 5, 6, 7).
- **Proportion:** signatures, values, copy and tests; the only code-like text is the generated module sources, which are exact.
- **Spec notes:**
  - §7.7's "stored versions" is implemented per version row (Scope decisions).
  - The overview's "published diff is one usage field" holds for pi-durable only; chord and pi-ai 1.7.0 have real changes outside what PiDroid imports (Task 9 verifies).
