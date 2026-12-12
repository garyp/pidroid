# Plan 2a — rulings and owner decisions made during execution

Every decision recorded in the plan 2a execution ledger (`.superpowers/sdd/2026-11-28-pidroid-v2-phase2a-extension-loader/progress.md`) and its pre-flight scan (`preflight.md`, P1–P27), in order. Owner decisions start with "Owner". Rulings were made by Claude on the owner's behalf; each says what it costs if wrong. Limits accepted at the final review, and the follow-ups that belong to plan 2b, are in "Known limits / deferred" at the end.

## Owner decisions

- Owner 2026-11-28: plan 2a reviewed; all five proposals accepted. Execution subagent-driven, as in 1d.
- Owner 2026-11-28 (plan questions): no frozen JS intrinsics before extensions load (`ses` lockdown not adopted; the Phase 4 split is the fix); Pi packages to 1.7.0 in plan 2b; install sources are agent drafts only (no "Install from a folder"); background awake cap of 60 minutes, then pause, plus a **Keep going** notification; codemode in plan 2c tries spike A′ first.
- Owner 2026-11-28: attachments belong to their conversation, are deleted with it, and are in backups (Task 0).
- Owner 2026-11-28: root is a hidden, message-less system conversation; the first real conversation is auto-created as #2; every visible conversation is deletable. Delete waits for upstream Pi Durable deletion (earendil-works/pi#11026, PR #12562 `Harness.deleteConversations`), so Task 0 ships the hidden root, attachments per conversation and the inbox in backups, without Delete.

## Pre-flight rulings (P1–P27)

All accepted as written in `preflight.md`, except P2 (amended, then superseded) and P11 (superseded). Cost if wrong, unless stated: rework of the task that relied on it.

- P1 (Task 0): `submit_text` computes the target once (`submit_target()`, root's id "1" when none) and checks attachments against that conversation's `/inbox/attachments/<id>/`; the composer clears chips when the shown conversation changes. Cost: a race that attaches a file to the wrong conversation.
- P2 (Task 0): delete aborts the conversation upstream and removes its row; root not deletable. Amended by the owner (Home pins go with their conversation), then superseded: no Delete in 2a (root hidden instead). Cost: none (not built).
- P3 (Task 0): `/inbox` follows the `/files` export rule (regular files and directories, no size cap); `export::FORMAT` 2, older archives refused. Cost: a large inbox makes a large backup.
- P4 (Tasks 0, 2, 3, 8 → 6): one `policy.db` v4 bump in Task 6 covers every 2a stored-format change, no migration; until then old data fails closed. Cost: pre-2a data dirs must be deleted (no users, CLAUDE.md).
- P5 (Task 1): tests that used `globalThis.__host` move to debug-only paths; Node tests install one delegating `Proxy` before importing `host.ts`. Cost: test churn only.
- P6 (Task 1): no `debug_eval_untrusted`; `debug_eval` already loads an untrusted module. Cost: none.
- P7 (Task 2): the notice key is per path for `fs` (per day), capability-wide otherwise; the card shows exactly what Always grants (`describe(req)`). Cost: a day's notice cap can fill with distinct fs paths.
- P8 (Task 1): lease tests run against `Broker` directly through a public `lease_task` hook. Cost: one more test-facing function.
- P9 (Tasks 6, 8): `stage` stores opaque card JSON (Task 8 serializes `ProposalCard`); Task 6 adds `ExtensionRejected` to audit. Cost: card shape checked only by Task 8's code.
- P10 (Task 6): restore empties `ext-staging` with the dropped proposal rows; `cache/ext-js` stays (content-addressed). Cost: stale cache entries until the next install wipes them.
- P11 (Tasks 4, 7): `NoModules` resolves `agent` to itself; extensions load inside `build_parts` (start, restart, recovery); one retry per extension. Superseded in part by the Task 4 allow-list (see Task 4 ruling). Cost: as superseded.
- P12 (Task 7): transpile before `load_module`, outside the 2 s slice; `ModuleSource::load` only returns cached JS. Cost: none found.
- P13 (Tasks 2, 5, 7): reserved names are every `BUILTIN_EXTENSIONS` name plus `fit-images`, `image-budget`, the debug-tools name, `extension-install` and `media`, pinned by a test. Cost: a user who wants one of those names must pick another.
- P14 (Task 3): "UI attached" = app process in the foreground (`ProcessLifecycleOwner`) via `Native.uiVisible`. Cost: a visible but non-resumed activity keeps the pause until `onResume`.
- P15 (Task 3): `Platform::awake_paused`, Kotlin `AwakeNotifier` with one **Keep going** action behind `setAuthenticationRequired`, `Native.keepGoing`. Cost: more JNI surface.
- P16 (Task 3): the awake pause is in memory; a process death restarts the 60-minute window. Cost: a killed-and-restarted app may run one more hour.
- P17 (Tasks 5, 9): tool-view checks live in `a2ui::check_tool_view`, used by the test, `parse_manifest` and the merge. Cost: none.
- P18 (Task 7): `isExtension` in one shared module; `fsRequest`/`MOUNTS` exported from `approvals.ts`. Cost: none.
- P19 (Tasks 7, 10): one copy of `ask-before-sharing`, shipped under `/resources/examples/extensions`. Cost: tests depend on the shipped example.
- P20 (Tasks 8, 9): a repeated fault of an installed extension's task reaches Rust and its notice offers **Turn off** (implemented as `ext_faulted` + `ExtensionFaulted`, once per day per version). Cost: faults outside pi-durable's own task kinds are not named.
- P21 (Task 8): a removed extension's tool call gets the Harness's `unavailable` error result; its own task kinds block (abort is 2b). Cost: blocked tasks until 2b.
- P22 (Task 10): the path is `runtime-js/agent-docs/docs/how-pi-works.md`. Cost: none.
- P23 (Task 0): commit with explicit paths, never `git add -A`. Cost: none.
- P24 (Task 5): `ext_*` test targets require `test-hooks`. Cost: they do not run without the feature.
- P25 (Tasks 5, 7): a declared request is a template; Rust validates literals at install and the filled request at `broker_check`; `./` stripped from entry and test paths. Cost: a bad placeholder fails at call time, not install.
- P26 (Task 0): pi-durable 1.6.1 (= 1.7.0) has no delete/archive; recorded. Cost: none.
- P27 (CLAUDE.md): `oxc` and `similar` are widely used; Android uses AndroidX only; no migrations (P4); upstream patterns cited. Cost: none.

## Rulings during execution

- Ruling: accept P1–P27, P2 amended (pins go with their conversation; root not deletable). Cost: rework per ruling.
- Ruling: P16 accepted (pause in memory). Cost: one more hour after a process death.
- Ruling: P2 superseded (no Delete in 2a; root hidden). Cost: none.
- Ruling (Task 0): staged chips dropped when a requested switch fails (`chat:<id>` refused, `newConversation` fails); the files stay. Cost: the user re-attaches. Superseded by the final fix wave, which restores them.
- Ruling (Task 1, narrowed): `pidroid-debug-host` and `agent` resolve only for bases outside `ext:`, `install:` and `pidroid:*@`; extension code never imports them, debug APKs included. Cost: none.
- Ruling (Task 2): `grep` `/shared` reads reserve memory too, and the reservation sets the provider's read limit; M2 (a day's notice cap can fill with fs paths) accepted under P7. Cost: grep reads count against the 64 MiB budget.
- Ruling (Task 2 minors): a `/shared` file that grew between stat and read is skipped by grep as "too large"; empty files briefly reserve the cap; grep holds at most 1 MiB after release. Cost: rare skipped files.
- Ruling (Task 3): the awake pause parks in-process JS work too (wake timer stopped, `harness.resume` refused until **Keep going** or app open), with no abort. Cost: a running step may finish first.
- Ruling (Task 3): #7 (visible-not-resumed keeps the pause) accepted; #6 silent low-importance channel is a known limit. Cost: the user may miss the notification.
- Ruling (Task 3): `debugSchedulingPaused` in the release bundle (read-only, reachable only from Rust) accepted; `apply_lock` held during storage recovery on app open accepted. Cost: none found.
- Ruling (Task 4): an allow-list of (base, name) pairs replaces the deny-list of extension bases; release `NoModules` refuses everything; the `eval` intrinsic stays (2c codemode); loader panics are caught and import attributes refused. Cost: every new generated-module pair must be listed.
- Ruling: P11 superseded by the Task 4 allow-list. Cost: none.
- Ruling (Task 5, superseded): transpile on a big-stack thread. Superseded by the next ruling.
- Ruling (Task 5): transpile extension source in the isolated converter (`Op::Transpile`, 64 MiB thread, 10 s, 2 MiB out); the cache stays in core; core links no oxc. Cost: one converter call per cache miss; APK +3.62 MiB (recovered in part by the final fix wave's stripping).
- Ruling (Task 5): M4 accepted (device placeholder declarations fail closed at `broker_check`). Cost: a bad declaration fails at call time.
- Ruling (Task 6): M4 — restore keeps extensions as they were; Task 9's restore confirmation lists the restored extensions (name, version, active). Cost: a user who skims the confirmation restores extension code they did not expect.
- Ruling (Task 7): trips are attributed by the JS stack (`JS_GetScriptOrModuleName` → `ext:<name>@<version>/`); only the culprit is turned off, at load and at run time; unattributed trips switch to no-extensions mode after 2 in a row (in memory, one notice). Boot is always paused until extensions load. Cost: an extension that trips only through host code is not named.
- Ruling (Task 8): the parallel-tool-call crash (`MessageChannel is not defined`) is fixed in its own task (8b, `setImmediate` shim per upstream pi-durable's writer), not deferred. Cost: none.
- Ruling (Task 8): diff capped at 256 KiB, `MAX_CARD_BYTES` back to 512 KiB, proposal views rebuilt only when the store changes; deactivate holds the parts lock; the activating key is cleared by a drop guard. Cost: a diff over the cap is cut (the card says so).
- Ruling (final review): the final fix wave is: transient errors keep the version active; the pin covers the manifest; tool views re-published after a boot and read off the async thread; `ext_on_stack` re-entry guard; staged chips restored on a failed switch; a2ui wording; strip `libpidroid_convert.so` symbols; plan table nits; this document. Not in the wave: pi-durable 1.7.0 (plan 2b), a Rust catalog check, the Settings/cache simplification. Cost: as listed under Known limits.

## Rulings in the final fix wave (2026-12-01)

- Ruling (item 1): only Busy, Timeout and Crashed from the converter are transient (`TranspileError::Unavailable`); `ConvertError::Failed` (the converter could not run, or reported an error) stays a refusal and turns the version off, as the brief lists. A pin check that cannot read the files (any OS error except missing, not a directory, symlink loop or `ENXIO`) is transient (`ExtError::Io`). A Busy converter is asked once more after 500 ms. Cost: a file that always times out or crashes the converter is retried at every runtime build (up to 10 s each) and never turned off; a desktop install missing its `pidroid-convert` binary turns extensions off.
- Ruling (item 2): the pin check compares the parsed `package.json` (`Snapshot::manifest`) with the row's parsed manifest, not bytes. Cost: none (the loader uses the parsed manifest).
- Ruling (item 3): `installed` is published with `send_replace` on every store read that misses the cache, which includes the first one after each boot. Cost: pages re-read the (cached) tool views after store changes that did not change them.
- Ruling (item 7): the `keepDebugSymbols` lines were in the `debug` build type block, but `packaging` there resolves to the module-wide DSL, so both Rust libraries kept their symbol tables in the release APK. They are now set per variant (AGP `variant.packaging.jniLibs.keepDebugSymbols`), so AGP strips **both** release libraries (`libpidroid_core.so` too, which `scripts/test.sh`'s comment already assumed). x86_64 release APK: 72,878,559 → 65,494,063 bytes. Cost: release native crashes in logcat are unsymbolized (symbolize against the debug build or the unstripped cargo output).

## Known limits / deferred

Accepted at the final review (triaged "leave"):

- Task 7: an install that fails after evaluation keeps its timers until the runtime restarts (OD-13).
- Task 7: detached and shared `ArrayBuffer` edges of the pending-exception fix in `quickjs.rs`.
- Task 7: the hanging-load test uses a fresh conversation.
- Task 7: a load timeout also counts an unattributed strike; attributed trips do not reset the unattributed count.
- Task 8: a retried activation trip reports `RuntimeRestarted`; the card shows the proposal-time previous version.
- Task 8: `proposal_view`/`extension_views` live in `ui/app.rs`, not `ui/inbox.rs`; an oversize-capabilities card error is opaque.
- Task 8: JSON escaping can push a quote-heavy 256 KiB diff over `MAX_CARD_BYTES` (fails closed; the error names the card, not the diff).
- Task 8: deactivate's uninstall runs under `parts.read()`, bounded only by the CPU slice; no test of the rebuild after an uninstall failure; `extension_views` skips the installed refresh when `proposals()` fails.
- Task 8b: `drainTimer` stays set after a CPU-trip-cancelled drain (the runtime is already dead); cosmetic indentation and a no-op test access.
- Task 9: `ToolRow.active` null means every view sends actions; the faulted notice's **Turn off** acts on the name, not the faulted version.
- Final review: the JS catalog check runs on a different read than the snapshot, and restored versions never get it. Accepted because Flutter's catalog still refuses unknown components; installed tool views render with `SurfaceView`'s wire config (`_wireConfig`), not `ValidationConfig.strict`.
- Final review: the Settings state machinery and the `Arc`-pointer cache keys are more complex than needed; a draft directory's name may differ from its manifest name (harmless).
- Declined to judge (accepted residuals): extension powers share one heap (OD-13/14); the diff cut at 3,000 lines / 256 KiB can hide code; the Inbox re-sends up to 8 × 512 KiB cards; no minimum display time on Install; grants are global, not per extension (O8); a compromised converter could poison the transpile cache (each install wipes it).

Plan 2b follow-ups:

- Tests for `EXT_LOAD_TIMEOUT` (and a self-importing top-level await).
- Tests that a revoked read blocks proposals, and for the JS `toolViewError` path.
- Pi packages (pi-durable and friends) to 1.7.0, checking the changelog for `Harness.deleteConversations` (earendil-works/pi#11026) and then Delete conversation.
- Abort the blocked task kinds of a removed extension (P21).
- Bound the converter retries: a version whose source times out or crashes the converter on every load is retried at
  every runtime build (up to ~10 s of boot each) and shows as active with no tools. Retry Timeout/Crashed once, then
  treat a second failure on the same file as Refused (turned off with the usual notice). Ruling (fix-wave re-review):
  parked to 2b — no loop or notice spam; cost if wrong: slow boots for a user with such an extension until 2b.
- `ext/proposal.rs` ~110–119: when the previous version's pin check fails with an I/O error the card diffs against
  no files (all code shows as new); fix the comment and consider showing "previous files unreadable".
- scripts/test.sh: add `oxc_[a-z_]+-[0-9.]+/src` to the release core string grep (release core is now stripped).
