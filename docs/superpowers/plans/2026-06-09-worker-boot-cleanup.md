# Worker Boot Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove the OPFS path-migration code (no longer needed — sole user, no old data) and start `createStrongholdAuthStorage` in parallel with the OPFS init chain to move it off the critical path.

**Architecture:** Two independent changes to `worker.ts::init()`. The migration removal is a pure deletion across ~7 files. The authStorage parallelization starts the Stronghold Promise right after `setJsDriverRegistry` (which is the earliest point the Tauri IPC proxy is exercised) and awaits it immediately before `createAgentSessionRuntime` — the first callsite that actually needs the value. Everything in between (opfsInit, approvals, modelsJson, settings, resourceLoader, sessionManager) runs concurrently with authStorage. `migrationMs` is removed from all instrumentation because the timed phase no longer exists.

**Tech Stack:** TypeScript, Vite (`npm run build`), vitest (`npm test`)

---

## Files

| File | Change |
|---|---|
| `src/agent/worker.ts` | Remove migration call + `migrationMs`; move `createStrongholdAuthStorage` earlier |
| `src/stubs/opfs-path-migration.ts` | **Delete** |
| `tests/opfs-path-migration.test.ts` | **Delete** |
| `src/stubs/opfs-paths.ts` | Remove `PATH_MIGRATION_MARKER` + `OLD_TO_NEW_PATHS` |
| `src/pi-rpc/types.ts` | Remove `migrationMs` from `worker_boot_breakdown` type |
| `src/types/global.d.ts` | Remove `migrationMs` from `WorkerBootTimings` |
| `src/App.tsx` | Remove `migrationMs` from `workerBootBreakdown` assignment |
| `tests/perf/baseline.ts` | Remove `migrationMs` from `WorkerBootBreakdown` interface and log |

---

### Task 1: Delete migration files and clean up opfs-paths.ts

**Files:**
- Delete: `src/stubs/opfs-path-migration.ts`
- Delete: `tests/opfs-path-migration.test.ts`
- Modify: `src/stubs/opfs-paths.ts`

- [ ] **Step 1: Delete the migration source file**

```bash
rm src/stubs/opfs-path-migration.ts
```

- [ ] **Step 2: Delete the migration test file**

```bash
rm tests/opfs-path-migration.test.ts
```

- [ ] **Step 3: Remove migration-only exports from opfs-paths.ts**

`src/stubs/opfs-paths.ts` currently has these migration-only lines (lines 18 and 24-38). Remove them, leaving the file as:

```ts
// src/stubs/opfs-paths.ts
//
// Canonical OPFS paths for PiDroid-managed state. All live under
// /home/user/.pi/ so that Plan B can mount OPFS at that single prefix.
//
// The OPFS mount in Plan B will serve everything under /home/user/.pi/;
// pi-coding-agent's own session paths (/home/user/.pi/agent/sessions/...)
// are already under this prefix.

export const PI_ROOT = "/home/user/.pi";

export const PATH_MODELS_JSON = `${PI_ROOT}/models.json`;
export const PATH_SETTINGS_GLOBAL = `${PI_ROOT}/settings/global.json`;
export const PATH_SETTINGS_PROJECT = `${PI_ROOT}/settings/project.json`;
export const PATH_APPROVALS_JSON = `${PI_ROOT}/extensions/.approvals.json`;
export const PATH_RESOURCES_DIR = `${PI_ROOT}/resources`;
export const PATH_EXTENSIONS_DIR = `${PATH_RESOURCES_DIR}/extensions`;

export function extensionBundlePath(name: string): string {
  return `${PATH_EXTENSIONS_DIR}/${name}.js`;
}
```

- [ ] **Step 4: Run the test suite to confirm no migration tests remain**

```bash
npm test
```

Expected: 0 test files related to migration, all remaining tests pass. The deleted test file (`tests/opfs-path-migration.test.ts`) should not appear in the output.

- [ ] **Step 5: Commit**

```bash
git add src/stubs/opfs-path-migration.ts src/stubs/opfs-paths.ts tests/opfs-path-migration.test.ts
git commit -m "chore(worker): remove OPFS path-migration (sole user, no old data to migrate)"
```

---

### Task 2: Remove migration call and migrationMs from worker.ts

**Files:**
- Modify: `src/agent/worker.ts`

- [ ] **Step 1: Remove the import**

At line 105 of `src/agent/worker.ts`, remove this line:

```ts
import { runOpfsMigrationWithLock } from "../stubs/opfs-path-migration";
```

- [ ] **Step 2: Remove the migration call and migrationMs variable**

In `init()`, the current opening is:

```ts
  const bootStart = t();

  // Step 0: Migrate any pre-/home/user/.pi/ OPFS data to the new layout.
  // Must run before any code touches OPFS paths that may have moved. Web
  // Locks serialize against a concurrent service-worker boot.
  await runOpfsMigrationWithLock();
  const migrationMs = t() - bootStart;
```

Replace with (comment block removed, just the start marker):

```ts
  const bootStart = t();
```

- [ ] **Step 3: Remove migrationMs from server.emit**

The `server.emit({ type: "worker_boot_breakdown", ... })` call currently begins:

```ts
  server.emit({
    type: "worker_boot_breakdown",
    migrationMs,
    mountSnapshotMs,
```

Replace with:

```ts
  server.emit({
    type: "worker_boot_breakdown",
    mountSnapshotMs,
```

- [ ] **Step 4: Remove migration= from the console.log**

The console.log currently reads:

```ts
      `[pidroid] worker boot breakdown: total=${totalMs.toFixed(0)}ms` +
      ` migration=${migrationMs.toFixed(0)} mountSnapshot=${mountSnapshotMs.toFixed(0)}` +
```

Replace with:

```ts
      `[pidroid] worker boot breakdown: total=${totalMs.toFixed(0)}ms` +
      ` mountSnapshot=${mountSnapshotMs.toFixed(0)}` +
```

- [ ] **Step 5: Verify the build fails with missing-field errors** (type is still wrong until Task 3)

```bash
npm run build
```

Expected: TypeScript errors in `src/pi-rpc/types.ts` area or structural errors — `migrationMs` is still declared in the type but no longer emitted. Errors confirm the type update is needed.

---

### Task 3: Remove migrationMs from all type definitions and consumers

**Files:**
- Modify: `src/pi-rpc/types.ts:316-332`
- Modify: `src/types/global.d.ts:7-34`
- Modify: `src/App.tsx:314-330`
- Modify: `tests/perf/baseline.ts:344-358`

- [ ] **Step 1: Remove migrationMs from the worker_boot_breakdown RPC type**

In `src/pi-rpc/types.ts`, the `worker_boot_breakdown` variant currently starts:

```ts
  | {
      type: "worker_boot_breakdown";
      migrationMs: number;
      mountSnapshotMs: number;
```

Replace with:

```ts
  | {
      type: "worker_boot_breakdown";
      mountSnapshotMs: number;
```

- [ ] **Step 2: Remove migrationMs from WorkerBootTimings in global.d.ts**

In `src/types/global.d.ts`, the `WorkerBootTimings` interface currently begins:

```ts
interface WorkerBootTimings {
  /** Time spent in runOpfsMigrationWithLock() (OPFS path migration, web-locked). */
  migrationMs: number;
  /** Time from after migration to end of setJsDriverRegistry() (mount snapshot + driver setup). */
  mountSnapshotMs: number;
```

Replace with (also update the `mountSnapshotMs` JSDoc since "after migration" is no longer accurate):

```ts
interface WorkerBootTimings {
  /** Time from worker start to end of setJsDriverRegistry() (mount snapshot + driver setup). */
  mountSnapshotMs: number;
```

- [ ] **Step 3: Remove migrationMs from the App.tsx assignment**

In `src/App.tsx`, the `worker_boot_breakdown` handler assignment currently begins:

```ts
          window.__pidroidPerfTimings.workerBootBreakdown = {
            migrationMs: ev.migrationMs,
            mountSnapshotMs: ev.mountSnapshotMs,
```

Replace with:

```ts
          window.__pidroidPerfTimings.workerBootBreakdown = {
            mountSnapshotMs: ev.mountSnapshotMs,
```

- [ ] **Step 4: Remove migrationMs from baseline.ts WorkerBootBreakdown interface and log**

In `tests/perf/baseline.ts`, the `WorkerBootBreakdown` interface currently begins:

```ts
interface WorkerBootBreakdown {
  migrationMs: number;
  mountSnapshotMs: number;
```

Replace with:

```ts
interface WorkerBootBreakdown {
  mountSnapshotMs: number;
```

Also in the `coldBootAndMeasure` log (a few lines below the interface), remove the `migration=` segment:

```ts
    console.log(
      `[perf] Worker boot breakdown: total=${b.totalMs.toFixed(0)}ms` +
      ` migration=${b.migrationMs.toFixed(0)} mountSnapshot=${b.mountSnapshotMs.toFixed(0)}` +
```

Replace with:

```ts
    console.log(
      `[perf] Worker boot breakdown: total=${b.totalMs.toFixed(0)}ms` +
      ` mountSnapshot=${b.mountSnapshotMs.toFixed(0)}` +
```

Also in `printMarkdownTable`, remove the migration row:

```ts
    console.log(`| OPFS migration (runOpfsMigrationWithLock) | ${b.migrationMs.toFixed(0)} ms |`);
    console.log(`| Mount snapshot + driver setup | ${b.mountSnapshotMs.toFixed(0)} ms |`);
```

Replace with:

```ts
    console.log(`| Mount snapshot + driver setup | ${b.mountSnapshotMs.toFixed(0)} ms |`);
```

- [ ] **Step 5: Verify build passes**

```bash
npm run build
```

Expected: exits 0 with no TypeScript errors.

- [ ] **Step 6: Run full test suite**

```bash
npm test
```

Expected: all tests pass (the migration tests were deleted in Task 1).

- [ ] **Step 7: Commit**

```bash
git add src/agent/worker.ts src/pi-rpc/types.ts src/types/global.d.ts src/App.tsx tests/perf/baseline.ts
git commit -m "chore(worker): remove migrationMs from boot breakdown instrumentation"
```

---

### Task 4: Parallelize authStorage initialization

**Files:**
- Modify: `src/agent/worker.ts`

Context: `createStrongholdAuthStorage` makes ~3 Tauri IPC round-trips to the Stronghold plugin (native key store, not OPFS). It has no dependency on `initOPFSStub` or any subsequent OPFS phase. Starting it as a Promise right after `setJsDriverRegistry` lets all OPFS phases run concurrently, cutting ~17ms from the critical path on the emulator (more on real devices where Stronghold init is slower).

- [ ] **Step 1: Move authStorage start to immediately after setJsDriverRegistry**

In `worker.ts::init()`, the current sequence after the mount snapshot block is:

```ts
  setJsDriverRegistry(jsDrivers);
  const mountSnapshotMs = t() - t0MountSnapshot;

  // Step 3: Opt-in to persistent OPFS storage...
  const t0Persist = t();
```

And much later (around line 310):

```ts
  // Step 5 / 6: Create AuthStorage...
  const t0AuthStorage = t();
  const authStorage = await createStrongholdAuthStorage({
    onPersistError: (err) => {
      console.error("[worker] Stronghold persist failed:", err);
      if (server) notifyCredentialPersistFailed(server, err);
    },
  });
  const authStorageMs = t() - t0AuthStorage;
```

Make two edits:

**Edit A** — add the Promise start right after `setJsDriverRegistry(jsDrivers)`:

```ts
  setJsDriverRegistry(jsDrivers);
  const mountSnapshotMs = t() - t0MountSnapshot;

  // Start authStorage immediately — it uses Tauri IPC to Stronghold (native
  // key store), has no OPFS dependency, and is the largest single boot phase.
  // Awaited below, just before createAgentSessionRuntime needs it.
  const t0AuthStorage = t();
  const authStoragePromise = createStrongholdAuthStorage({
    onPersistError: (err) => {
      console.error("[worker] Stronghold persist failed:", err);
      if (server) notifyCredentialPersistFailed(server, err);
    },
  });

  // Step 3: Opt-in to persistent OPFS storage...
  const t0Persist = t();
```

**Edit B** — replace the old sequential `await` block (the one that was at "Step 5/6") with just the await:

```ts
  // Await authStorage now — all preceding OPFS phases ran concurrently with it.
  const authStorage = await authStoragePromise;
  const authStorageMs = t() - t0AuthStorage;
```

The old `const t0AuthStorage = t();` + `createStrongholdAuthStorage({...})` block must be fully removed since it now lives above.

- [ ] **Step 2: Verify build passes**

```bash
npm run build
```

Expected: exits 0.

- [ ] **Step 3: Run full test suite**

```bash
npm test
```

Expected: all tests pass.

- [ ] **Step 4: Commit**

```bash
git add src/agent/worker.ts
git commit -m "perf(worker): start authStorage in parallel with OPFS init phases"
```
