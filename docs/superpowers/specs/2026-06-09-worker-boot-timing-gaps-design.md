# Worker Boot Timing Gaps — Design

**Date:** 2026-06-09
**Status:** Approved, pending implementation.
**Motivation:** `worker_boot_breakdown` already measures nine named phases, but three stretches between `bootStart` and the first measured phase (`persistMs`) are unaccounted for. The unmeasured gap grows with session history (`opfsInitMs`) and on cold boots (migration lock contention). Adding the missing measurements gives a complete picture before deciding which phases to parallelize (future investigation #4 from the WASM static asset serving design).

---

## Unmeasured stretches

| New field | Wraps |
|---|---|
| `migrationMs` | `runOpfsMigrationWithLock()` — the very first await after `bootStart` |
| `mountSnapshotMs` | `loadMountSnapshot()` through `setJsDriverRegistry()` — snapshot fetch + JS driver registry setup |
| `approvalsMs` | `primeSyncHandle(PATH_APPROVALS_JSON)` + `writeSystemApprovals()` — the untimed gap that currently sits between the end of `opfsInitMs` and the start of `modelsJsonMs` |

---

## Changes

### `src/pi-rpc/types.ts`

Add three fields to the `worker_boot_breakdown` event type (alongside the existing nine):

```ts
migrationMs: number;
mountSnapshotMs: number;
approvalsMs: number;
```

### `src/agent/worker.ts`

Wrap each of the three stretches with the existing `t()` helper pattern:

```ts
// Migration
const t0Migration = t();
await runOpfsMigrationWithLock();
const migrationMs = t() - t0Migration;

// Mount snapshot + driver setup
const t0MountSnapshot = t();
await loadMountSnapshot();
// ... driver registry setup ...
setJsDriverRegistry(jsDrivers);
const mountSnapshotMs = t() - t0MountSnapshot;

// Approvals (fill existing gap between opfsInitMs and modelsJsonMs)
const t0Approvals = t();
await primeSyncHandle(pathParts(PATH_APPROVALS_JSON));
try { await writeSystemApprovals(...); } catch { ... }
const approvalsMs = t() - t0Approvals;
```

Add the three new fields to the existing `server.emit({ type: "worker_boot_breakdown", ... })` call and to the `console.log` string (the `PIDROID_TEST_SEAM !== "1"` gate is unchanged — log is suppressed in test mode, event is always emitted).

### `src/App.tsx`

Forward the three new fields into `window.__pidroidPerfTimings.workerBootBreakdown` alongside the existing nine fields.

---

## Non-goals

- No new env flags.
- No behavior change. Boot sequence order is unchanged.
- No guarantee that all measured phases sum exactly to `totalMs` (small inter-phase gaps remain).

---

## Testing

- `npm test` — existing `worker_boot_breakdown` type-check catches any missed field updates.
- Manual dev run: verify the console log includes the three new fields with plausible values.
- No new test files needed.
