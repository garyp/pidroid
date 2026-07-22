---

# OPFS Handle Priming Separation

**Date:** 2026-07-21
**Status:** Draft (proposal, not yet implemented)

> Proposal to stop `initOPFSStub` from pre-opening a sync handle for every OPFS file at worker boot, and instead prime handles explicitly at each read site. Grounded in the post-**Plan B** architecture ([`docs/superpowers/plans/2026-05-26-fs-mount-mechanism-plan-b.md`](../plans/2026-05-26-fs-mount-mechanism-plan-b.md)), with a read-site audit against `main` and the interaction with the [extension-authoring security design](./2026-07-21-extension-authoring-security-design.md) that makes both the perf motivation and the latent gap matter.

## Motivation

`initOPFSStub()` still does two things in one pass at worker boot (`src/agent/fs-drivers/opfs-state.ts`, `populateShadow()`):

1. Walk the OPFS tree to populate the in-memory shadow tree — needed for sync `existsSync` / `statSync` / `readdirSync` correctness (`getFile()` for size + mtime, `shadowSetFile` / `shadowEnsureDir`).
2. Pre-open a `FileSystemSyncAccessHandle` for every existing file (`await _primeSyncHandle(childParts)` at `opfs-state.ts:210`).

Handle creation is the expensive part — measured at ~6 ms/file serial on Android:

| State | files | dirs | opfsInit |
|-------|-------|------|----------|
| Fresh install | 1 | 3 | 7 ms |
| After bash tests | 6 | 8 | 35 ms |

The current cold-boot baseline ([`docs/performance/baseline-2026-05.md`](../../performance/baseline-2026-05.md)) shows `initOPFSStub` at **9–14 ms** with a near-empty store, versus **~205 ms** for the Stronghold KDF (`authStorageMs`), still the dominant single phase. Projection is unchanged: at ~55 files (`~50` sessions), `opfsInit ≈ 330 ms`; at ~100 sessions, ~630 ms. The shadow-only walk (directory iteration + `getFile()` for metadata, no handle creation) is expected to be near-constant regardless of file count.

**A boot-sequencing nuance worth calling out:** the current boot sequence in `src/agent/worker.ts` starts the Stronghold credential store as an un-awaited promise (`credentialStorePromise`, line ~212) *before* `await initOPFSStub()` (line ~241), and only awaits it much later (line ~330). So `opfsInit` today runs **concurrently with** the ~205 ms Stronghold KDF and is largely hidden behind it. That masks the cost for now — but the moment `opfsInit` exceeds the Stronghold window (heavy users, many session files, or once `resources/` is populated by extension authoring) it re-enters the critical path. The separation below keeps `opfsInit` near-constant so it can never become the long pole.

The two responsibilities can still be cleanly separated: keep the shadow tree walk exactly as-is, remove handle creation from it, and rely on explicit `primeSyncHandle()` calls at each use site (a pattern already established throughout `worker.ts` and `pi-rpc-server.ts`).

## Current architecture (where priming lives now)

Plan B inverted the pre-refactor relationship. What used to be a single monolithic `src/stubs/node-fs.ts` is now spread across four modules:

| Concern | Module | Notes |
|---|---|---|
| Layer-1 sync dispatcher | `src/stubs/node-fs.ts` | Thin. Consults the mount snapshot + `LayerDispatchPolicy` (`js:opfs` only in v1) and delegates to the registered `OpfsDriver`. Re-exports `initOPFSStub` / `drainWriteBuffer` (from `opfs-state.ts`) and `primeSyncHandle` (from `opfs-fs-root.ts`) for backward compatibility. |
| OPFS sync I/O logic | `src/agent/fs-drivers/opfs.ts` (`OpfsDriver`) | Owns `readFileSyncRaw` / `writeFileSyncRaw` / `appendFileSync` / fd-based `openSync`/`readSync`/`writeSync`. This is where the **"OPFS handle not primed"** errors are thrown. |
| Shadow tree, deferred-write buffer, boot walk | `src/agent/fs-drivers/opfs-state.ts` | `initOPFSStub` → `populateShadow` (the walk that also primes, line ~210), `drainWriteBuffer`, `shadowSetFile`/`shadowLookup`/… |
| Sync-handle pool + priming primitive | `src/agent/opfs-fs-root.ts` | `primeSyncHandle`, `getSyncHandle`, `getCachedSyncHandle` (sync pool lookup), `evictHandle`. |

The **failure mode the whole proposal exists to prevent** is unchanged, only relocated. `OpfsDriver.readFileSyncRaw` (`opfs.ts:367`), when no pooled handle exists for the path:

- If the path is not in the shadow tree → synthetic `package.json` or `ENOENT`.
- If the path has buffered writes in `deferredWrites` → reconstructs current content from the buffer (so same-session write-then-read works with no priming).
- Otherwise (in the shadow tree, no deferred writes, no pooled handle) → **throws `readFileSync: OPFS handle not primed for "…" — call primeSyncHandle() first`**.

That last branch is exactly the case a file written in a *previous* session lands in: it's in the shadow tree (the walk populated its metadata) but has no deferred writes (nothing wrote it this session) and — absent the walk's priming — would have no pooled handle. The fd-based `readSync` (`opfs.ts:298`) throws the same error with no deferred-write fallback at all.

## Audit: which reads need explicit priming?

A full audit of every `readFileSync` / `readSync` / `createReadStream` call site in `src/` (excluding tests) against current `main`. Two source files read files that may have been written in a **previous session** without a preceding `primeSyncHandle()`:

### `src/agent/opfs-resource-loader.ts`

Reads from `PATH_RESOURCES_DIR` (`/home/user/.pi/resources/`) with no preceding prime, across five categories:

- Extension JS bundles — `readFileSync(extensionPath, …)` in the `extensions/*.js` scan loop (`loadExtensionsAsync`, line ~135).
- Skill files — `readFileSync(skillFile, …)` in the `skills/*/SKILL.md` scan loop (`getSkills`, line ~180).
- Prompt files — `readFileSync(filePath, …)` in the `prompts/*.md` scan loop (`getPrompts`, line ~240).
- Themes — `loadThemeFromPath(filePath)` in the `themes/*.json` scan loop (`getThemes`, line ~285). `loadThemeFromPath` reads via the `node:fs` alias → the same OPFS-backed stub, so it is subject to the identical priming requirement.
- `AGENTS.md` — `readFileSync(file, …)` in `getAgentsFiles` (line ~301).

### `src/agent/pi-rpc-server.ts`

- **`get_skill_content` RPC handler (line ~1292)** — `readFileSync(skill.filePath, …)` reads a `resources/skills/*/SKILL.md` file on demand when the user opens a skill. It is wrapped in try/catch and degrades to an RPC error rather than crashing the worker, but it is still an unprimed prior-session read.

**All other read paths are safe:**

- `PATH_APPROVALS_JSON` — explicitly primed in `worker.ts` (line ~249); `system-approvals.ts` reads it after that.
- `PATH_MODELS_JSON` — explicitly primed in `worker.ts` (line ~265).
- `PATH_SETTINGS_GLOBAL` / `PATH_SETTINGS_PROJECT` — explicitly primed in `worker.ts` (lines ~347–348).
- Active session file — explicitly primed before every `SessionManager.create()` / `switchSession()` in `worker.ts` and `pi-rpc-server.ts`.
- Session export temp file (`pi-rpc-server.ts` `export_session`, read at line ~1042) — explicitly primed at line ~1037 in the same handler.
- `createReadStream` (used by `SessionManager.list()` → `buildSessionInfo`) — delegates to `readFileSync` on already-primed session files.
- All other `readFileSync` callers write the file in the same session — the deferred-write buffer's read-reconstruction covers them.

**Why the gap is currently inert:** two independent reasons, either of which alone suffices today.

1. **`resources/` is empty in production.** No user-facing install mechanism exists yet. The agent's `write` tool routes through Tauri `fs_bridge`, which **hard-refuses JS-only mounts** — the agent physically cannot write to `/home/user/.pi/resources/` today (see [`2026-07-21-extension-authoring-security-design.md`](./2026-07-21-extension-authoring-security-design.md) §2–3).
2. **The walk still primes everything.** Because this proposal is unimplemented, `populateShadow` primes a handle for every existing file at boot, so even if `resources/` were populated from a prior session, the reads above would find a pooled handle.

Removing the walk's priming (the change below) eliminates reason 2. Reason 1 then becomes the only thing keeping the gap inert — and the extension-authoring work is specifically designed to remove reason 1. **The two must land together, or the explicit primes below must land first.**

## Changes

### `src/agent/fs-drivers/opfs-state.ts`

Remove `await _primeSyncHandle(childParts)` from inside the `if (handle.kind === "file")` branch of `populateShadow()` (line ~210). Everything else in the loop is unchanged: `getFile()` (for shadow metadata), `shadowSetFile()`, `shadowEnsureDir()`, and the recursive call.

Drop the now-irrelevant `TODO` comment above `populateShadow` about parallelizing handle priming in chunks of 16–32 (there is no priming left to parallelize). The `import { primeSyncHandle as _primeSyncHandle } from "../opfs-fs-root"` becomes unused here (`noUnusedLocals` will flag it) — remove it; `drainWriteBuffer` still uses its own reference.

### `src/agent/opfs-resource-loader.ts`

Add `await primeSyncHandle(pathParts(path))` immediately before each read that may hit a prior-session file. Concretely:

- Extension bundles: prime each `extensionPath` before `readFileSync` (line ~135).
- Skills: prime each `skillFile` before `readFileSync` (line ~180).
- Prompts: prime each `filePath` before `readFileSync` (line ~240).
- Themes: prime each `filePath` before `loadThemeFromPath` (line ~285).
- `AGENTS.md`: prime `file` before `readFileSync` (line ~301).

Note on synchronicity: `getSkills` / `getPrompts` / `getThemes` / `getAgentsFiles` are currently **synchronous** `ResourceLoader` methods, while `primeSyncHandle` is async. Options, in order of preference:

1. **Prime up front in `loadExtensionsAsync` (already async, called at boot and on every session replacement).** Have it prime every file under `resources/` it can enumerate, so the later sync getters find pooled handles. This keeps the `ResourceLoader` sync surface intact and mirrors how `worker.ts` primes settings/approvals before constructing the storage that reads them.
2. Prime lazily on the async `loadExtensionsAsync` path only and accept that a `resources/` populated mid-session (post-`/reload`) is primed on the next reload.

`primeSyncHandle` is exported from `src/stubs/node-fs.ts` (re-exported from `opfs-fs-root.ts`). `pathParts` is the small `"/a/b" → ["a","b"]` helper — define a local one (as `worker.ts` does at line ~178) or import a shared one; verify during implementation which is canonical.

### `src/agent/pi-rpc-server.ts`

In the `get_skill_content` handler, `await primeSyncHandle(...)` for `skill.filePath` before the `readFileSync` at line ~1292 (the handler is already async). `primeSyncHandle` is already imported in this file.

## What stays the same

- The shadow tree walk (directory iteration, `getFile()`, `shadowSetFile`, `shadowEnsureDir`) — unchanged, still required for metadata correctness. `existsSync` / `statSync` / `readdirSync` continue to work for every file regardless of priming.
- All existing explicit `primeSyncHandle()` calls in `worker.ts` and `pi-rpc-server.ts` — unchanged.
- The `primeSyncHandle` export from `opfs-fs-root.ts` (and its re-export from `node-fs.ts`) — unchanged.
- The deferred-write buffer, `drainWriteBuffer`, and `readFileSyncRaw`'s buffer-reconstruction fallback — unchanged. Same-session write-then-read (fork/clone) keeps working with no priming.
- The `WorkerBootTimings.opfsInitMs` boot phase and its log line — kept; the change is meant to make it near-constant, not remove it.

## Invariant going forward

Any code that calls `readFileSync()` / `readSync()` on a file that may have been written in a **previous** session MUST call `primeSyncHandle(pathParts(path))` before the read. The tree walk no longer acts as a silent safety net. The deferred-write buffer still covers files written in the **current** session (write then read without priming).

Concretely, the new hazard surface is anything reading from `/home/user/.pi/resources/` — precisely the tree that extension authoring will start populating.

**Post-implementation correction (the session-resume miss).** The read-site audit above audited `readFileSync`/`readSync`/`createReadStream` call sites **in `src/`** and concluded session files were safe because the *active* session file is primed before `create()`/`switchSession()`. That missed a read triggered *transitively through upstream*: `SessionManager.continueRecent()` → `findMostRecentSession()` → `readSessionHeader()` (all in `node_modules`) opens **every** session file's header via `openSync`+`readSync` to pick the most recent one — *before* any active session is selected or primed. With the walk no longer priming, that read threw "not primed"; upstream's `readSessionHeader` swallows the throw in a try/catch and returns null, so the session was silently dropped and `continueRecent` fell back to `create()` (a fresh ID every restart — the Bug-4 class). Fix: `primeSessionHandles()` (`src/agent/prime-session-handles.ts`) primes every session `.jsonl` before `continueRecent()` in `worker.ts`. Two lessons folded into the invariant:

1. **A `src/`-only audit is insufficient.** Reads reached through upstream APIs (`SessionManager`, `ResourceLoader`) are exactly where the boot walk's blanket priming was load-bearing. When calling a new upstream method that reads files, prime the whole candidate set up front, not just the file you expect to end up using.
2. **The "not primed" throw is not a reliable tripwire** because callers (upstream and ours) may catch it and degrade silently. The `OpfsDriver` now also `console.error`s an `[pidroid] OPFS handle-not-primed miss` canary at each miss, and `tests/android/session-resume.spec.ts` asserts that marker is absent across a boot/resume cycle — so a swallowed regression still fails a test.

## Interaction with extension authoring (why this matters now)

The [2026-07-21 extension-authoring security design](./2026-07-21-extension-authoring-security-design.md) makes the upstream *"write an extension file + `/reload`"* flow work under PiDroid's Rust boundary — which means `/home/user/.pi/resources/extensions/` (and, by extension, `skills/`, `prompts/`, `themes/`, `AGENTS.md`) will hold **files that persist across sessions**. That flips both halves of "why the gap is inert":

- It removes reason 1 (empty `resources/`).
- It makes `opfsInit` scale with resource count, not just session count — reinforcing the perf motivation.

So the sequencing constraint is explicit: **do not remove the walk's priming until the explicit primes in this doc are in place**, and treat the resource-loader / `get_skill_content` primes as a prerequisite for the extension-authoring feature rather than a follow-up. If extension authoring lands first with the walk still priming, the feature works but pays the full `opfsInit` cost on every boot; if the walk's priming is removed first without the explicit primes, the first read of a persisted extension/skill throws "not primed".

## Testing

- **Unit tests (vitest):** `tests/opfs-driver.test.ts` and `tests/node-fs-opfs.test.ts` already cover the "not primed" error family and the deferred-write reconstruction path. Add a case asserting that a file present in the shadow tree but never primed and never written this session throws "not primed" on `readFileSync` (guards against silently reintroducing a walk-priming dependency), plus a case that `loadExtensionsAsync` primes handles so a subsequent sync getter read succeeds. OPFS real I/O is not exercised in the Node env, so these assert the contract, not the storage.
- **Android (`npm run test:android`, or a targeted subset):** **Mandatory** — this changes worker-side OPFS boot behavior (`src/agent/**`), which unit tests cannot fully exercise (real `FileSystemSyncAccessHandle`, MessagePort, Tauri IPC). Cover: (a) boot with an empty store, (b) boot after sessions exist, then read/write through the bash tool, (c) — once extension authoring exists or via a test seam that writes a `resources/skills/*/SKILL.md` before boot — read that skill via `get_skill_content` and load it via the resource loader, confirming no "not primed" throw.
- **Manual verification:** after the change, `opfsInitMs` in the boot breakdown (`window.__pidroidPerfTimings.workerBootBreakdown`) should show near-constant scaling as session/resource count grows. The baseline (7 ms at 1 file, 35 ms at 6 files pre-change; 9–14 ms in the current cold-boot baseline) is the reference.
