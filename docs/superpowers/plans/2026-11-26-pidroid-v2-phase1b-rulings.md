# Plan 1b — rulings and owner decisions made during execution

Every decision recorded in the plan 1b execution ledger, in order (plus plan 1a's later entries for Tasks 13b/14). Owner decisions are marked Owner/O*. Each says what it costs if wrong where recorded.

## Plan 1a, after the first rulings record
- Owner 2026-11-26: implement 13b and 14 as planned now; capability discussion later (lifts O4 hold).
- T14 review (ad84afa2f31e0fb54): Approved, 4 minors no action. Ruling: accept unrequested tool field in approval JSON and resume exit 3 — both useful, documented — cost: none. Merge waits on 13b review + flaky lock-release test investigation.
- T13b review (ae5196c4c2d89f420): Needs fixes — Important: Allow(Once) on request_grant dead end. Fix round 1 sent: refuse Once for request_grant in Rust + once_allowed flag; normalize newlines in agent_says; Cf/Zl/Zp refused in card capability fields too (1b carry-over pulled in); channel test comment + 5 s bound. Ruling: flaky lock-release test is bounded async teardown on drop (close() is the sync path) — cost: reopen right after drop without close may briefly see DataDirLocked.
- T13b fix re-review (aeb29ef6b475cbd8b): Approved. Ruling: Cf chars (ZWNJ/ZWJ/soft hyphen) refused in fs paths/URLs everywhere, not only on cards — fails closed; revisit in 1c by rendering escaped on cards — cost: files with ZWNJ (Persian/Indic names) unreachable by the agent.
- Owner O12 (2026-11-26): backup/restore is rarely used — no optimization effort; restore only in a special state with the rest of the app shut down (no runtime guards against concurrent restore). Apply in 1b/1c.
- Owner 2026-11-26: support all valid filenames incl. RTL/ZWNJ (Cf) in a later phase — replace the blanket Cf refusal in fs paths/URLs with escaped rendering on cards. Go ahead with 1b.
- Owner O13 (2026-11-26): remove response-side secret scrubbing in egress (request-side placeholder/binding/redirect stripping stays). Task in plan 1b.

## Plan 1b
- Owner: subagent-driven execution approved 2026-11-26; O12 (restore rarely used, special shut-down state), O13 (remove response scrubbing).
- Preflight (a8f9ae2d9aa1a4214): table in preflight.md — 27 pairs, 12 conflicts. Rulings (all per preflight suggestions; applied to the plan text before Task 1):
- Ruling Q1 (R1): HostBridge Keystore calls take an alias; self-tests use their own probe alias, never the app's — cost if wrong: none.
- Ruling Q2 (R2): one close bound, close_timeout (15 s, matches restore bound); drop App::shutdown(bound) — cost: none.
- Ruling Q3 (R3): status logged after start completes; test expects missing_key — cost: none.
- Ruling Q4 (R4): App writes wakelock reports, transitions only — cost: fewer diagnostics rows.
- Ruling Q5 (R5): safCall takes an args JSON (max, recursive, ...) — cost: none.
- Ruling Q6 (R6): MockServer moves to debug source set in Task 6 — cost: none.
- Ruling Q7 (R7): drop exit_reason_logged as a test; log line only — cost: exit-reason path checked on Pixel.
- Ruling Q8 (R8): device self-tests write under an Always grant, not a lease — cost: none.
- Ruling Q9 (R9): drop OffsetClock and JNI tz plumbing; use SystemClock (libc localtime follows zone changes on bionic); one self-test compares Rust's offset with Kotlin's — cost if wrong: a zone change seen late until process restart (self-test would catch).
- Ruling Q10 (R10): App methods touching the tokio RwLock are async — cost: none.
- Ruling Q11 (R11): wake_is_single_flight deterministic via a test hook holding resume; count excludes start's resume — cost: none.
- Ruling Q12 (R12): SAF self-tests don't call takePersistableUriPermission on the app's own test provider — cost: persist path checked on Pixel.
- Ruling Q13: smaller defects fixed in plan — storage_conformance [[test]] required-features; storage_policy_db_is_locked and boot_rearms_alarm made deterministic/asserting; release bytecode uses strip_source so no JS source embedded.
- Ruling Q14 (simplify, owner "keep it simple"): drop per-entry SEAL_FORMAT byte (file format 2 versions entries; K1 satisfied); drop HostBridge catch-all (Rust clears/converts exceptions); drop App::answer_approval until 1c; FsError constructors pub(crate); scripts/test.sh builds x86_64 only, no separate cargo ndk check (arm64 built by Gradle assemble) — cost: arm64-only compile errors surface at assemble time.
- Wave A plan: T1, T2, T12 now (parallel worktrees from b2c6c00), T4, T5 next (disk). Ruling: run independent Linux tasks in parallel worktrees per owner's request for parallelism — cost: merge conflicts in shared files (small).
- Ruling: don't add a single deadline — restore kills the process after shutdown anyway (O12: no restore optimization); Task 3 documents the real worst case in close()/close_timeout docs — cost: restore may start up to ~35 s later on a Rust-side hang.
- Ruling: no Rust cap on total awake time from wake hints in 1b — all runtime JS is trusted in 1b and could keep tasks running anyway; revisit with Phase 2 untrusted extension JS (record as Phase 2 entry condition) — cost: buggy JS could keep the service/wakelock on.
- Ruling: carry T1 Minors 2 (O_NONBLOCK on open_private read) and 3 (list() shouldn't open values; zeroize set() plaintext) into Task 6 (it touches the cipher for Keystore); Minor 1 (openat on keys/) accepted per spec; Minor 4 (1a 0755 keys/ error wording) moot — no 1a users (O11). Task 6 also: Kotlin Arrays.fill the doFinal byte[]; Keystore error text distinguishes missing alias vs failure; update jni.rs doc.
- T5 review (aae3b29cc14f866fe): Approved; Minors: bytecode module name fixed to "agent" (refuse/document other names), runtime→agent layering of the guard, comment that strip_source needs strip_debug=false, release opt-level for host QuickJS. Ruling: carry the strip_debug comment and name check into Task 6 notes; layering accepted — cost: none.
- T4 re-review (a506e3c5cebc59461): Approved. Ruling: carry Minor 1 (check provider read len vs MAX_SHARED_READ) and Minor 3 (clear reader handles/byte count on runtime teardown) into Task 9 notes; Minor 2 accepted (mkdir -p on /shared needs Read; picked trees carry read) — cost: write-only grant can't mkdir -p; Minor 4 accepted.
- T6 review (a98ce3107905e8e1b): Approved. Rulings: Minor 1 (MockServer bind failure crashes debug launch) and Minor 2 (AndroidBridge::new error crashes onCreate, skips last_error) carried into Task 7 notes; Minor 3 (serde to_vec realloc copies of value) accepted — values are plain Strings elsewhere anyway; Minor 4 per spec; Minor 5 (debug/release share target dir → rebuild on switch) accepted. list() decrypting is unavoidable (binding sealed with value) — accepted. Task 8 must add the lifecycle manifest permissions.
- T7 review (a8ee7eba0347b5456): Approved. Ruling: carry Minor 1 (drop BROWSABLE from the self-test activity; verify runcloud open-url still works), Minor 2 (script fails fast on a FATAL EXCEPTION/crash of app.pidroid.debug; timeout counted from launch), Minor 3 (shared check_storage_result with exact count) into Task 8; Minors 4–6 accepted.
- T8 re-review (a55b3e0d0e5c2919c): Approved. Ruling: carry Minor 1 (clear unsettled/resuming even if the resume task panics — scope guard) and Minor 2 (arm a HEARTBEAT backstop alarm while unsettled, so a crash during Agent::start still recovers — spec §7.1 "always one alarm") into Task 9; Minor 3 (microsecond race Terminal→app_opened) accepted — cost: due work waits until next open.
- T9 review (a791cbbe888227f95): Needs fixes — I1 re-pick undo leaves stale grants inheritable by a new tree with the same name; I2 boot crash loop via backstop every ~60 s. Ruling: I2 fixed with exponential backoff of the backstop alarm (streak in prefs, 2^min(streak,6) × 60 s, cap 1 h) — keeps spec §7.1 'always one alarm', lets Durable restartLimit still fault the task — cost: a crash-looping app retries less often. Fix round 1 sent with minors 1,2,3.
- T9 re-review (a838434dd084db425): Needs fixes — freshness decided in Kotlin (crash window leaves stale grants). Round 2: Rust decides (revoke unless exact read grant exists). Ruling: backoff streak reset during resumed-work crashes accepted — Durable restartLimit 10 faults the task and ends the loop — cost: up to ~10 quick restarts before faulting.
- T10 review (a779056a31e5afb42): Approved. Ruling: carry Minors 1 (disable Cancel while checking/restoring; sweep pidroid-inspect-* at inspect start), 2 (finish() instead of finishAndRemoveTask after relaunch), 3 (debug auto() guarded by savedInstanceState==null), 5 (self-test DONE line / script asserts expected test count) into Task 11; Minor 4 (delete partial copy) cheap → Task 11 too; Minor 6 raw error text accepted for 1b (1c UI).
- Final review 1b (b2c6c00..b6bc2f1, 564 KB) dispatched: A Rust a2f71705af4963050, B Android afff40bd9464aaca1 (opus). Ruling: split in two scopes (size) — cost: cross-scope issue could fall between (both told to follow contracts across).
- Ruling: one fix wave (final-fix-wave.md) covering both reviews' Importants + cheap Minors.
- Ruling: restore drops all fs:/shared grants — tree→URI map is install state, not in the archive — cost: user re-picks folders and re-approves writes after a restore.
- Ruling: ignore exit records with description "remove task" for user Stop (Recents swipe) — spec names only Task Manager Stop — cost: if a Pixel records Task Manager Stop with that description, the stop isn't honoured (checklist verifies).
- Ruling: transient start failure → Failed waits until app open (no alarm-driven retry) — keeps App simple; rare — cost: scheduled work after a transient boot failure waits for the user.

## Phase 2 entry conditions (cumulative)
- Rust binds tool-call id and task id (leases) before untrusted extension JS shares the runtime.
- Rust-side cap on total awake time driven by wake hints.
- A resume failing with BadResult while the last wake is active keeps renewing the wakelock — bound it.
- Concurrent /shared opens can briefly hold several 32 MiB buffers before the budget re-check.

## Later phases
- Support all valid filenames incl. RTL/ZWNJ (Cf): replace the blanket Cf refusal with escaped rendering on approval cards.
- 1c: request POST_NOTIFICATIONS at first run; bind the restore preview to the archive digest; listing /shared itself asks (picked trees grant only their prefix); human-readable restore/export errors.
- Owner: boot time ~375-385 ms bytecode on the emulator vs the 300 ms guideline (OD-18) — decide after the Pixel measurement.
- Owner Pixel checklist: android/README.md.
