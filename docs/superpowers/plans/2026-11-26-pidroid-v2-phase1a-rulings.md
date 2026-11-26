# Plan 1a — rulings made during execution

Every decision recorded in the plan 1a execution ledger, in the order made. Owner decisions are marked O*. Each says what it costs if wrong where recorded.

- Preflight: 10 findings (table in preflight.md). Rulings:
- Ruling P1: Task 2 adds test-only Agent::debug_load_module/debug_call (Tasks 10, 13a, 16 need module load + named calls) — §6.3 unchanged — cost if wrong: small extra test surface.
- Ruling P2: Agent::grants() and the Agent's Broker move into Task 9 (9 and 11 consume them; 13a produced them too late); proptest dep added in Task 5 — cost: none.
- Ruling P3: Task 3 busy_loop_interrupted reports CPU readings via a test host fn (runtime is poisoned after); fresh CpuAccount per runtime (discard-and-reopen) — cost: none.
- Ruling P4: Task 12b updates Task 5's ssrf_unallowed_literal_blocked and the two Phase 0 OriginNotAllowed tests to the CapabilityRequired outcome; Task 5 adds a unit test of the send-path literal check — cost: none.
- Ruling P5: 13a/13b add an @notes.md fixture and test-only cwd /files; `required` handled for all calls (not nested-only); invalid request_grant → CapabilityDenied, no approval — spec §7.3 — cost: none.
- Ruling P6: Accept as interim and record in plan Rulings at final: Android jni.rs uses FileKeyCipher until 1b Keystore (§7.3); Task 17 restores only `always` grants (once/time-boxed are ephemeral, §7.4) — cost: Keystore must land in 1b.
- Ruling P7: Task 16 updates 13b's host_table.txt (diag_report) and lists storage/mod.rs; a failed boot counts as a recovery attempt (3 attempts, §7.4) — cost: none.
- Ruling P8: Approval id = "apr_" + first 16 hex of sha256; one approval per non-Allow request in gate (§7.3 step 4) — cost: none.
- Ruling P9: Wall-clock-fragile mandated tests: loop on thread CPU (Task 3), widen deadlines (5, 18), stall the mock for live export (17), accept the verbatim tool-paths.ts port with its parity test (13a) — cost: slower tests.
- Ruling P10: Mechanical edits outside a task's Files list are permitted where needed ([[test]] entries, lib.rs mods, updating existing call sites/literals, test hooks); implementers must list each in their report — reviewers judge them normally — cost: none.
- Simplification review (simplify-review.md): 8 proposals, 12/20 tasks already simple. Rulings:
- Ruling S1: Task 3 leaky-bucket CPU budget replaces rolling-window ring (keeps thread-CPU clock, load slice, R-c) — cost: none to bounds.
- Ruling S2: Task 9 dir reader in JS over list call; drop Rust dir-reader table + 3 host fns (binary-reader table stays for rename case) — cost: none.
- Ruling S3: Task 4 TextDecoder carry-over bytes on the JS object; drop Rust decoder table/cap/test — cost: none.
- Ruling S4: Task 17 drop 8 GiB unpack cap (regular files/dirs only, uncompressed tar ⇒ bounded by archive size) — cost: none.
- Ruling S5: Tasks 9/11 two VFS caps (256 shared handles, 20,000 total watch entries) — cost: none.
- Ruling S6: Task 15 reuses Task 6 once-per-day notice fn (local day); drop 3 dedupe columns — cost: none.
- Ruling S7: Task 14 drops exact --url/--method grant flags and budget-limit setting; KEEPS secrets set/remove — cost: exact grants only via approvals until 1c.
- Ruling O1 (owner-approved 2026-11-25): Task 4 (native table caps incl. S3 decoder change) deferred to Phase 2 with extensions. Task 5 consumes the Phase 0 egress request table directly; Task 9's handle cap is defined locally (no shared Task 4 pattern). Record in plan Rulings at final.
- Task 4: deferred to Phase 2 (Ruling O1).
- Ruling C1: SsrfBlocked audit row is owned by Task 12b (broker-checked egress has the audit sink) — carry in its dispatch.
- Ruling R7a: typify runs in build.rs (build-dependency) writing OUT_DIR/wire.rs instead of import_types! — keeps §6.3 generated types with serde-only runtime graph — cost if wrong: none (same generated code).
- Ruling B1: nested explicit deny returns GateVerdict::Deny (ratified); Tasks 9/13 map it to CapabilityDenied.
- Ruling B2 (handoff → Task 13a): pending approvals expire/cancel when their task ends; add bulk dismiss (cap of 100 liveness).
- Ruling B3 (handoff → Task 12b): Exact(Net) grants never cover redirect hops (fail closed, expected); keep Authorized per-fetch and Rust-side only.
- Ruling V1: reader read capped at 16 MiB per call (clamped); vfs_read refuses files > 64 MiB (invalid) — cost if wrong: large single-file reads must use the reader.
- Ruling V2: directory rename-source / recursive-remove refused if an unexpired deny (→CapabilityDenied) or ask (→CapabilityRequired) grant exists strictly below — preserves "any applicable deny wins" — cost: one broker query per dir op.
- Ruling V3 (handoff → Task 10): JS FinalizationRegistry closes leaked VFS reader handles.
- Ruling V4 (handoff → Task 10): JS reader loops until full length or EOF (Rust caps 16 MiB per call).
- Ruling V5: listFiles refuses via check_below (no pruning) — simple, consistent with V2.
- Ruling V6: MAX_READ_CHUNK 1 MiB; vfs_read deleted (no callers); b64ToBytes table-based decode; whole-file reads refused > 16 MiB via reader_info, single preallocated buffer — supersedes V1 numbers — cost: files > 16 MiB need streaming APIs.
- Ruling W1: polling inside pending vfs_watch_next is ratified (nothing outlives runtime) — deviation from "a Rust task polls".
- Ruling W2: per-poll non-consuming recheck (check_below + still-allowed / covered_by); on Deny/Ask stop watch with failed/permission_denied, audit once — cost: a cheap query per 200 ms poll.
- Ruling K1 (handoff → plan 1b Keystore): key-dir/key-file mode checks + O_NOFOLLOW; AAD = name ‖ canonical binding JSON; sealed-format version byte; zeroize key material.
- Ruling E1: egress reads bindings/provider origins/values via shared handle; Agent::secrets() wrapper refreshes it on set/remove; in-flight fetch may finish with old value — cost: RwLock read per hop.
- Ruling E2: model branch limited to ProviderConfig.origin; placeholder rule before authorize_hop.
- Ruling O2 (owner-approved 2026-11-25): drop Task 4 entirely (not deferred); remove the rolling CPU budget (leaky bucket) and SQLite/VFS CPU charging; keep per-slice thread-CPU watchdog, trusted load slice, heap cap, and the Phase 0 hang fix. Supersedes O1 for Task 4.
- Ruling O3: folder grant = whole subtree; drop deny/ask grants below an allowed folder (remove check_below and nested precedence); keep per-mount defaults and capability-level deny.
- Ruling O4: keep simple folder-level path grants for now; do a capability-system design exploration before writing much more permission code (13b request_grant, 14 grant CLI wait).
- Ruling O5: binary buffers for host-call bytes (no base64/JSON for payloads) — also removes 1 MiB chunking, which fixes 13a Important 2.
- Ruling O6: OS file watching (inotify via notify crate) for app-private mounts; polling only where unavailable.
- Ruling O7: secrets in one sealed file (atomic replace), not a policy.db table.
- Ruling O8: Option C (simple folder grants) for now; revisit capabilities later with the goal "security by construction" — code that lacks a capability cannot open the file / call the tool, rather than checking tables/leases.
- Ruling O9: a "once" approval = a lease covering one whole tool call (all its host operations), ending at call end or after 10 minutes.
- Ruling O10: grants/leases stay in policy.db.
- Ruling X1: waves by file overlap — Wave 1 parallel in worktrees {R1 CPU removal, R2 folder subtree, R3 secrets file, R4 13a fixes}; then R6 (watch, after R2), then R5 (byte buffers, touches everything), then R7 (lease). Each task: own worktree branch, task review, then controller merges into claude/fervent-cannon-lvas0s and runs scripts/test.sh after each merge.
- Ruling X2: notify crate — use latest stable 8.x, not 9.0.0 (days old) — cost: none unless 9.x-only API needed.
- R2: review Approved. Before merge: rebase onto ccdd519, Minor 1 (audit migration-4 prune), Minor 2 (allow can't override Deny default test). Ruling X3: migration slot 4 = R2, R3 moves to slot 5 and rebases after R2 merges.
- R2: fix (minors 1,2) folded into 72d9746 (rebased onto 665206b). complete (1d173a2..72d9746), merged ff, workspace tests pass, pushed. Minor-fix re-review skipped (two small additions: audit insert + test; covered by tests) — Ruling X4.
- Ruling O11 (owner 2026-11-26): no backwards-compat/migration code pre-release; one current schema; older data refused with 'delete the data dir'. Recorded in CLAUDE.md. R3 does the squash (single schema, drop migrations 4/5 and the VACUUM scrub).
- Ruling X5 (controller error fix): wave3-common told tasks to keep SCHEMA VERSION 1 while adding tables — contradicts O11/CLAUDE.md ("bump the version, refuse older data"). After T15+T16 merge, bump policy SCHEMA VERSION to 2 (done in Task 17 dispatch, which owns schema validation).
- T18 review (a7fb893ab55ce4529): Approved. Minors 1 (config.toml force=true) and 2 (assert BadHandle on policy sql_open) sent to implementer; Minor 3 (quota map in non-hook builds) accepted as harmless. Ruling: plan 1b must build Rust from core/ (or verify OMIT_LOAD_EXTENSION) — cost if wrong: authorizer still denies load_extension.
- Ruling: deferred T17 minors — inspect staging next to archive (unlocked), preview/restore not bound by digest (revisit with trusted UI in 1c), junk db/** names accepted (inert) — cost: low.
- T17 follow-up 2434317 (7 minors). Ruling: pin export scrypt work factor below decrypt cap so own backups can't be refused — sent to implementer.
- Final review (7ab366e..977359d) dispatched in two scopes: A security boundary a0ec9e33e1e55bd51, B runtime/lifecycle ae55ab6ca460129ca (opus). Ruling: split final review in two scopes — diff is 1.2 MB, too big for one pass — cost: a cross-scope issue could fall between them (both told to follow invariants across).
- Ruling: fix wave includes both reviewers' Importants plus cheap minors (final-fix-wave.md); policy.db lock fix done now rather than start of 1b — it affects whether revokes stick — cost: small extra scope.
- Ruling: response-body secret scrubbing documented as residual risk, not implemented — a bound origin reflecting the key back is unlikely for provider APIs — cost: a reflecting origin would expose its own key to JS.
- Ruling: Phase 2 entry condition — Rust must bind tool-call id/task id (leases) before untrusted extension JS shares the runtime. Carry into Phase 2 plan.
- Ruling: 1b carry-overs — build Rust from core/ (.cargo/config.toml), JNI must call close() + CloseTimeout test, Keystore cipher with K1/R3 hardening.
- Final fix wave a6f5e64cfa4e0d99a: 977359d..23c54c4 all 16 items; test.sh passed; pushed. Ruling: items 1/2 conflict — a live ApprovalChannel now keeps the dir locked (policy.db), but runtime/storage are released — cost: an embedder holding a channel blocks restore until it drops it. Ruling: 1b must set TMPDIR to app cache dir before exposing inspect_archive via JNI.

## Carried into plan 1b
- Build Rust from `core/` so `.cargo/config.toml` (no load_extension) applies.
- JNI calls `Agent::close()`; tie ApprovalChannel/GrantAdmin/ModelBudget handles to the agent's lifetime; add CloseTimeout test.
- Keystore cipher with K1/R3 hardening (key-file modes, O_NOFOLLOW, AAD, format byte, zeroize).
- Set TMPDIR to the app cache dir before exposing inspect_archive.
- Refuse bidi/format (Cf) characters in approval-card tool name and agent_says.
- jni.rs conformance-policy.db is opened without the lock; fix before exposing.

## Phase 2 entry condition
- Rust must bind tool-call id and task id (leases) before untrusted extension JS shares the runtime.
