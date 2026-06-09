---

# OPFS Handle Priming Separation

**Date:** 2026-06-09
**Status:** Draft

## Motivation

`initOPFSStub()` does two things in one pass:

1. Walk the OPFS tree to populate the in-memory shadow tree (needed for `existsSync` / `statSync` / `readdirSync` correctness)
2. Pre-open a `FileSystemSyncAccessHandle` for every existing file (`_primeSyncHandle`)

Handle creation is the expensive part — measured at ~6 ms/file serial on Android:

| State | files | dirs | opfsInit |
|-------|-------|------|----------|
| Fresh install | 1 | 3 | 7 ms |
| After bash tests | 6 | 8 | 35 ms |

Projection: at 50 sessions (~55 files), `opfsInit ≈ 330 ms`; at 100 sessions, ~630 ms. `authStorage` (Stronghold init, ~260 ms) is the dominant boot cost today, but OPFS init will rival it for heavy users. The shadow-only walk (directory iteration + `getFile()` for metadata, no handle creation) is expected to be near-constant regardless of file count.

The two responsibilities can be cleanly separated: keep the shadow tree walk exactly as-is, remove handle creation from it, and rely on explicit `primeSyncHandle()` calls at each use site (a pattern already established throughout `worker.ts` and `pi-rpc-server.ts`).

## Audit: which reads need explicit priming?

A full audit of every `readFileSync` and `readSync` call site in `src/` (excluding tests) found one gap:

**`src/agent/opfs-resource-loader.ts` — `loadExtensionsAsync()`**

Reads four categories of files from previous sessions via `readFileSync()` with no preceding `primeSyncHandle()`:
- Extension JS bundles under `resources/extensions/*.js`
- Skill files under `resources/skills/*/SKILL.md`
- Prompt files under `resources/prompts/*.md`
- `resources/AGENTS.md`

All other read paths are safe:
- `PATH_APPROVALS_JSON` — explicitly primed in `worker.ts`
- `PATH_MODELS_JSON` — explicitly primed in `worker.ts`
- `PATH_SETTINGS_GLOBAL` / `PATH_SETTINGS_PROJECT` — explicitly primed in `worker.ts`
- Active session file — explicitly primed before every `SessionManager.create()` / `switchSession()` in `worker.ts` and `pi-rpc-server.ts`
- Session export temp file (`pi-rpc-server.ts`) — primed immediately before the read in the same handler
- All other `readFileSync` callers write the file in the same session (deferred-write buffer covers them)

**Why the gap is currently inert:** The resources directory (`/home/user/.pi/resources/`) is always empty in production. Extension files can only be written to OPFS from inside the worker (the agent's `write` tool is blocked at the Rust layer for JS-only mount paths). No user-facing install mechanism exists yet (extension installation via `install_extension` RPC is a planned future feature). Once that feature lands, the gap becomes a real failure mode.

## Changes

### `src/agent/fs-drivers/opfs-state.ts`

Remove `await _primeSyncHandle(childParts)` from inside the `if (handle.kind === "file")` branch of `populateShadow()`. Everything else in the loop is unchanged: `getFile()` (for shadow metadata), `shadowSetFile()`, `shadowEnsureDir()`, and the recursive call.

Remove the `dirs` stat from the counter (files-only is sufficient for the log) and drop the `TODO` comment about parallel priming (no longer relevant once priming is removed).

The `[opfs-stub] init:` log line changes to: `files=${stats.files}` only.

### `src/agent/opfs-resource-loader.ts`

In `loadExtensionsAsync()`, add `await primeSyncHandle(pathParts(filePath))` immediately before each `readFileSync()` that may read a file from a previous session. Concretely:

- Extension JS bundles: in the `extensions/*.js` scan loop, prime each `extensionPath` before reading it
- Skill files: in the `skills/*/SKILL.md` scan loop, prime each `skillFile` before reading it
- Prompt files: in the `prompts/*.md` scan loop, prime each `filePath` before reading it
- AGENTS.md: prime the `filePath` before reading it

`primeSyncHandle` and `pathParts` are not currently imported in this file; the implementation adds them from `"../stubs/node-fs"` and `"../stubs/opfs-paths"` (or wherever `pathParts` is defined — verify during implementation).

## What stays the same

- The shadow tree walk (directory iteration, `getFile()`, `shadowSetFile`, `shadowEnsureDir`) — unchanged, still required for metadata correctness
- All existing explicit `primeSyncHandle()` calls in `worker.ts` and `pi-rpc-server.ts` — unchanged
- The `primeSyncHandle` export from `node-fs.ts` — unchanged
- The deferred-write buffer and `drainWriteBuffer` — unchanged
- The `[opfs-stub] init:` log line — kept, file count only

## Invariant going forward

Any code that calls `readFileSync()` on a file that may have been written in a previous session MUST call `primeSyncHandle(pathParts(path))` immediately before the read. The tree walk no longer acts as a silent safety net. The deferred-write buffer still covers files written in the current session (write then read without priming).

## Testing

- **Unit tests (vitest):** No change needed — OPFS is not exercised in the Node/vitest environment.
- **Android (`npm run test:android:bash`):** Covers the boot path, `initOPFSStub`, shadow tree metadata queries, and basic file I/O through the bash tool. Must pass before declaring done.
- **Manual verification:** After the change, the `[opfs-stub] init:` log and `opfsInit=Xms` in the boot breakdown should show reduced time and near-constant scaling. The baseline measurements (7 ms at 1 file, 35 ms at 6 files) are the pre-change reference.
