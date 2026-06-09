# Worker Boot Timing Gaps Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add `migrationMs`, `mountSnapshotMs`, and `approvalsMs` to the `worker_boot_breakdown` event so every boot phase has a measured duration.

**Architecture:** Three additive changes: extend the RPC type, add timing wrappers in `worker.ts`, and forward the new fields in `App.tsx`. TypeScript strict mode enforces all three must stay in sync — a type update in `types.ts` makes `worker.ts` and `App.tsx` fail to compile until all three emit/assign sites are updated.

**Tech Stack:** TypeScript, Vite (`npm run build` = `tsc --noEmit && vite build`), vitest (`npm test`)

---

## Files

| File | Change |
|---|---|
| `src/pi-rpc/types.ts:316-328` | Add 3 fields to `worker_boot_breakdown` event type |
| `src/agent/worker.ts:186-263` | Add timing wrappers for migration, mount snapshot, approvals |
| `src/agent/worker.ts:509-531` | Emit + console.log the 3 new fields |
| `src/App.tsx:314-327` | Forward 3 new fields to `window.__pidroidPerfTimings` |

---

### Task 1: Extend the `worker_boot_breakdown` type

Adding the fields here first makes the compiler flag the two sites that must also be updated.

**Files:**
- Modify: `src/pi-rpc/types.ts:316-328`

- [ ] **Step 1: Add the three new fields to the type**

In `src/pi-rpc/types.ts`, the `worker_boot_breakdown` variant starts at line 316. Add `migrationMs`, `mountSnapshotMs`, and `approvalsMs` after `type: "worker_boot_breakdown"` so they are clearly grouped with the phases that precede `persistMs`:

```ts
  | {
      type: "worker_boot_breakdown";
      migrationMs: number;
      mountSnapshotMs: number;
      persistMs: number;
      opfsInitMs: number;
      approvalsMs: number;
      modelsJsonMs: number;
      authStorageMs: number;
      settingsMs: number;
      resourceLoaderMs: number;
      sessionManagerMs: number;
      runtimeMs: number;
      rpcServerMs: number;
      totalMs: number;
    }
```

- [ ] **Step 2: Verify the build now fails with missing-field errors**

```bash
npm run build
```

Expected: TypeScript errors pointing at `src/agent/worker.ts` (the `server.emit(...)` call) and `src/App.tsx` (the `workerBootBreakdown = { ... }` assignment), complaining that `migrationMs`, `mountSnapshotMs`, and `approvalsMs` are missing. This confirms the type is wired correctly.

---

### Task 2: Add timing wrappers in `worker.ts`

**Files:**
- Modify: `src/agent/worker.ts:186-263`

- [ ] **Step 1: Time the migration phase**

In `src/agent/worker.ts`, `init()` starts at line 185. The migration call (line 191) immediately follows `const bootStart = t();` with nothing in between, so `bootStart` is the migration start. Replace:

```ts
  const bootStart = t();

  // Step 0: Migrate any pre-/home/user/.pi/ OPFS data to the new layout.
  // Must run before any code touches OPFS paths that may have moved. Web
  // Locks serialize against a concurrent service-worker boot.
  await runOpfsMigrationWithLock();
```

with:

```ts
  const bootStart = t();

  // Step 0: Migrate any pre-/home/user/.pi/ OPFS data to the new layout.
  // Must run before any code touches OPFS paths that may have moved. Web
  // Locks serialize against a concurrent service-worker boot.
  await runOpfsMigrationWithLock();
  const migrationMs = t() - bootStart;
```

- [ ] **Step 2: Time the mount snapshot + driver setup phase**

The mount snapshot fetch starts right after the migration call (currently line 199) and ends at `setJsDriverRegistry(jsDrivers)` (currently line 215). Wrap the block:

```ts
  // Fetch the mount snapshot from Rust and build the JS driver registry.
  // ...
  await loadMountSnapshot();
```

becomes:

```ts
  const t0MountSnapshot = t();
  // Fetch the mount snapshot from Rust and build the JS driver registry.
  // ...
  await loadMountSnapshot();
```

And after `setJsDriverRegistry(jsDrivers);` add:

```ts
  setJsDriverRegistry(jsDrivers);
  const mountSnapshotMs = t() - t0MountSnapshot;
```

- [ ] **Step 3: Time the approvals phase**

The approvals prime + write currently sits in an untimed gap between the end of `opfsInitMs` (after `await initOPFSStub()`) and the start of `t0ModelsJson`. Wrap it:

Replace:

```ts
  // Step 4a: Pre-prime the OPFS sync handle for the system approvals ledger and
  // write SHA-256 hashes for bundled system extensions so ResourceLoaderAdapter
  // can load them without prompting the user. Best-effort: if the write fails
  // (e.g. Rust write_approvals policy gate not yet approved), log and continue.
  await primeSyncHandle(pathParts(PATH_APPROVALS_JSON));
  try {
    await writeSystemApprovals(PATH_APPROVALS_JSON, [
      { name: "permission-gate", source: permissionGateSource },
    ]);
  } catch (e) {
    console.warn("[worker] writeSystemApprovals failed (non-fatal):", e);
  }
```

with:

```ts
  // Step 4a: Pre-prime the OPFS sync handle for the system approvals ledger and
  // write SHA-256 hashes for bundled system extensions so ResourceLoaderAdapter
  // can load them without prompting the user. Best-effort: if the write fails
  // (e.g. Rust write_approvals policy gate not yet approved), log and continue.
  const t0Approvals = t();
  await primeSyncHandle(pathParts(PATH_APPROVALS_JSON));
  try {
    await writeSystemApprovals(PATH_APPROVALS_JSON, [
      { name: "permission-gate", source: permissionGateSource },
    ]);
  } catch (e) {
    console.warn("[worker] writeSystemApprovals failed (non-fatal):", e);
  }
  const approvalsMs = t() - t0Approvals;
```

---

### Task 3: Emit and log the new fields

**Files:**
- Modify: `src/agent/worker.ts:509-531`

- [ ] **Step 1: Add new fields to `server.emit`**

The emit block (around line 509) currently reads:

```ts
  server.emit({
    type: "worker_boot_breakdown",
    persistMs,
    opfsInitMs,
    modelsJsonMs,
    authStorageMs,
    settingsMs,
    resourceLoaderMs,
    sessionManagerMs,
    runtimeMs,
    rpcServerMs,
    totalMs,
  });
```

Replace with (field order matches chronological boot order):

```ts
  server.emit({
    type: "worker_boot_breakdown",
    migrationMs,
    mountSnapshotMs,
    persistMs,
    opfsInitMs,
    approvalsMs,
    modelsJsonMs,
    authStorageMs,
    settingsMs,
    resourceLoaderMs,
    sessionManagerMs,
    runtimeMs,
    rpcServerMs,
    totalMs,
  });
```

- [ ] **Step 2: Add new fields to the console.log**

The console.log block (around line 523) currently reads:

```ts
  if (import.meta.env.PIDROID_TEST_SEAM !== "1") {
    console.log(
      `[pidroid] worker boot breakdown: total=${totalMs.toFixed(0)}ms` +
      ` persist=${persistMs.toFixed(0)} opfsInit=${opfsInitMs.toFixed(0)}` +
      ` modelsJson=${modelsJsonMs.toFixed(0)}` +
      ` authStorage=${authStorageMs.toFixed(0)} settings=${settingsMs.toFixed(0)}` +
      ` resourceLoader=${resourceLoaderMs.toFixed(0)} sessionManager=${sessionManagerMs.toFixed(0)}` +
      ` runtime=${runtimeMs.toFixed(0)} rpcServer=${rpcServerMs.toFixed(0)}`,
    );
  }
```

Replace with:

```ts
  if (import.meta.env.PIDROID_TEST_SEAM !== "1") {
    console.log(
      `[pidroid] worker boot breakdown: total=${totalMs.toFixed(0)}ms` +
      ` migration=${migrationMs.toFixed(0)} mountSnapshot=${mountSnapshotMs.toFixed(0)}` +
      ` persist=${persistMs.toFixed(0)} opfsInit=${opfsInitMs.toFixed(0)}` +
      ` approvals=${approvalsMs.toFixed(0)} modelsJson=${modelsJsonMs.toFixed(0)}` +
      ` authStorage=${authStorageMs.toFixed(0)} settings=${settingsMs.toFixed(0)}` +
      ` resourceLoader=${resourceLoaderMs.toFixed(0)} sessionManager=${sessionManagerMs.toFixed(0)}` +
      ` runtime=${runtimeMs.toFixed(0)} rpcServer=${rpcServerMs.toFixed(0)}`,
    );
  }
```

---

### Task 4: Forward new fields in `App.tsx` and `global.d.ts`

**Files:**
- Modify: `src/types/global.d.ts:7-28`
- Modify: `src/App.tsx:314-327`

- [ ] **Step 1: Add new fields to `window.__pidroidPerfTimings.workerBootBreakdown`**

The assignment block (around line 315) currently reads:

```ts
        if (ev.type === "worker_boot_breakdown") {
          window.__pidroidPerfTimings.workerBootBreakdown = {
            persistMs: ev.persistMs,
            opfsInitMs: ev.opfsInitMs,
            modelsJsonMs: ev.modelsJsonMs,
            authStorageMs: ev.authStorageMs,
            settingsMs: ev.settingsMs,
            resourceLoaderMs: ev.resourceLoaderMs,
            sessionManagerMs: ev.sessionManagerMs,
            runtimeMs: ev.runtimeMs,
            rpcServerMs: ev.rpcServerMs,
            totalMs: ev.totalMs,
          };
        }
```

Replace with:

```ts
        if (ev.type === "worker_boot_breakdown") {
          window.__pidroidPerfTimings.workerBootBreakdown = {
            migrationMs: ev.migrationMs,
            mountSnapshotMs: ev.mountSnapshotMs,
            persistMs: ev.persistMs,
            opfsInitMs: ev.opfsInitMs,
            approvalsMs: ev.approvalsMs,
            modelsJsonMs: ev.modelsJsonMs,
            authStorageMs: ev.authStorageMs,
            settingsMs: ev.settingsMs,
            resourceLoaderMs: ev.resourceLoaderMs,
            sessionManagerMs: ev.sessionManagerMs,
            runtimeMs: ev.runtimeMs,
            rpcServerMs: ev.rpcServerMs,
            totalMs: ev.totalMs,
          };
        }
```

- [ ] **Step 2: Add the three new fields to `WorkerBootTimings` in `src/types/global.d.ts`**

`WorkerBootTimings` (lines 7-28) declares the shape of `window.__pidroidPerfTimings.workerBootBreakdown`. Replace it with:

```ts
interface WorkerBootTimings {
  /** Time spent in runOpfsMigrationWithLock() (OPFS path migration, web-locked). */
  migrationMs: number;
  /** Time from after migration to end of setJsDriverRegistry() (mount snapshot + driver setup). */
  mountSnapshotMs: number;
  /** Time from worker start to the end of navigator.storage.persist(). */
  persistMs: number;
  /** Time spent in initOPFSStub() (walk OPFS + prime all existing sync handles). */
  opfsInitMs: number;
  /** Time to prime the approvals sync handle + write system extension SHA-256 hashes. */
  approvalsMs: number;
  /** Time to prime the models.json sync handle + write it to OPFS. */
  modelsJsonMs: number;
  /** Time spent creating StrongholdAuthStorage. */
  authStorageMs: number;
  /** Time to prime settings handles + construct OPFSSettingsStorage. */
  settingsMs: number;
  /** Time spent in OPFSResourceLoader.loadExtensionsAsync(). */
  resourceLoaderMs: number;
  /** Time to create SessionManager + prime initial session file handle. */
  sessionManagerMs: number;
  /** Time spent in createAgentSessionRuntime(). */
  runtimeMs: number;
  /** Time spent in createPiRpcServer() (final wiring). */
  rpcServerMs: number;
  /** Total worker init() duration (sum of all above, approximately). */
  totalMs: number;
}
```

- [ ] **Step 3: Verify the build passes**

```bash
npm run build
```

Expected: exits 0 with no TypeScript errors.

- [ ] **Step 4: Run the full test suite**

```bash
npm test
```

Expected: all tests pass (green).

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/types.ts src/types/global.d.ts src/agent/worker.ts src/App.tsx
git commit -m "feat(worker): add migrationMs, mountSnapshotMs, approvalsMs to boot breakdown"
```
