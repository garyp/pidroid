# Filesystem Mount Mechanism — Plan B (Layer 1 OPFS dispatcher + WASI dispatcher)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Complete the unification of PiDroid's three filesystem layers under the mount registry that Plan A introduced. Phase 3 extracts `OpfsDriver` from `src/stubs/node-fs.ts` and rewrites that file as a thin sync dispatcher. Phase 4 replaces WASI's hardcoded `/work` / `/tmp` dispatch with snapshot-driven dispatch via `LayerDispatcher`, and adds `MemFsDriver` mounted at `/tmp`. After Plan B, all three layers consult one mount table.

**Architecture:** OpfsDriver implements `JsFsDriverSync` and owns the OPFS sync-handle pool + shadow tree + deferred-write buffer. `node-fs.ts` becomes a layer-1 sync dispatcher that consults the snapshot, applies the layer-1 policy (allows `js:opfs` only), enforces interface compatibility, and dispatches to the registered sync driver. MemFsDriver implements `JsFsDriver` async, wrapping the existing per-process `MemFsRoot` state map. WASI dispatch (`wasi-fs-tauri.ts`) uses `LayerDispatcher` directly for all syscalls; `/work` ceases to exist (paths under `/` resolve to `SandboxDriver`).

**Tech Stack:** Rust + Tauri 2.x, TypeScript + Vite + vitest + Playwright, Web Workers, OPFS sync handles, WASI + JSPI.

**Scope:** Phases 3 and 4 of the spec at [`docs/superpowers/specs/2026-05-26-fs-mount-mechanism-design.md`](../specs/2026-05-26-fs-mount-mechanism-design.md). Plan A (Phases 0, 1, 2, 5) has already landed.

**CI policy:** Every phase ends with full test suite green. Each task ends with a commit. Android emulator verification is required after any change to `src/agent/**`, `src/stubs/**`, `src/tool-worker/**`, or `src-tauri/src/**` per AGENTS.md.

---

## Phase 3 — Layer 1 OPFS stub becomes a sync dispatcher

Goal: `src/stubs/node-fs.ts` becomes a thin layer-1 sync dispatcher. The OPFS handle pool, shadow tree, and deferred-write buffer extract into `src/agent/fs-drivers/opfs.ts` as `OpfsDriver` (implementing `JsFsDriverSync`). pi-coding-agent's internal `readFileSync` / `writeFileSync` etc. behave identically; non-OPFS paths now throw the clear layer-1 error.

### Task 3.1: Move the OPFS implementation into a driver module

**Files:**
- Create: `src/agent/fs-drivers/opfs.ts`
- Modify: `src/stubs/node-fs.ts` (will become the dispatcher in Task 3.2; this task just moves the OPFS internals out)

The current `src/stubs/node-fs.ts` is ~700 lines mixing the OPFS sync-handle pool, shadow tree, deferred-write buffer, public sync APIs (`readFileSync`, `writeFileSync`, etc.), and the `initOPFSStub` / `primeSyncHandle` / `drainWriteBuffer` boot helpers. Read it carefully first.

- [ ] **Step 1: Inspect the current node-fs.ts**

```bash
wc -l src/stubs/node-fs.ts
grep -n '^export\|^function\|^async function\|^class\b\|^const _' src/stubs/node-fs.ts | head -40
```

- [ ] **Step 2: Create the driver module**

`src/agent/fs-drivers/opfs.ts` should expose an `OpfsDriver` class implementing `JsFsDriverSync`. The class owns the OPFS state (pool, shadow tree, deferred-write buffer). Its constructor takes the mount prefix (e.g. `"/home/user/.pi"`) so it can compute full OPFS-internal paths from rel-paths.

The high-level shape:

```ts
// src/agent/fs-drivers/opfs.ts
//
// JS sync driver backed by OPFS. Owns the sync-handle pool, shadow tree,
// and deferred-write buffer that used to live in src/stubs/node-fs.ts.

import { Buffer } from "buffer";
import type { JsFsDriverSync } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";
// ... import existing helpers from opfs-fs-root (getCachedSyncHandle, evictHandle, etc.)

export class OpfsDriver implements JsFsDriverSync {
  readonly kind = "opfs";
  readonly capabilities: Capabilities = { readable: true, writable: true };

  // The OPFS path-parts derived from the mount prefix. E.g. "/home/user/.pi"
  // → ["home", "user", ".pi"]. All rel-path calls are joined with this base.
  private readonly basePathParts: string[];

  constructor(mountPrefix: string) {
    this.basePathParts = mountPrefix.replace(/^\/+/, "").split("/").filter(Boolean);
  }

  // ... all sync methods, taking rel-paths and joining with basePathParts

  readFileSync(rel: string, _ctx: FsCallContext): Uint8Array {
    const parts = [...this.basePathParts, ...rel.split("/").filter(Boolean)];
    // ... existing OPFS readFileSync logic, keyed by `parts`
  }

  // ... etc for writeFileSync, existsSync, statSync, readdirSync, mkdirSync, unlinkSync
}

// Boot-time helpers preserved (called by worker.ts):
//   - initOPFSStub() — walks OPFS root, populates shadow tree, pre-opens handles
//   - primeSyncHandle(parts) — opens a sync handle for the given path
//   - drainWriteBuffer() — flushes deferred writes

export { initOPFSStub, primeSyncHandle, drainWriteBuffer } from "./opfs-state";
```

The boot-time helpers (`initOPFSStub`, `primeSyncHandle`, `drainWriteBuffer`) are not tied to a specific mount; they operate on the global OPFS state. Extract them into a sub-module `src/agent/fs-drivers/opfs-state.ts` that the `OpfsDriver` class also uses internally.

Actually, the simplest approach: leave the existing helpers (handle pool, shadow tree, deferred-write buffer, `initOPFSStub`, `primeSyncHandle`) in their current home (`src/agent/opfs-fs-root.ts` + `src/stubs/node-fs.ts` internals). Then `OpfsDriver` imports and uses them. The driver becomes an adapter that translates rel-paths to OPFS path-parts.

Use whichever approach has lower blast radius. Both work.

- [ ] **Step 3: Add a unit test verifying the driver's sync API matches the current behavior**

Create `tests/opfs-driver.test.ts`:

```ts
import { describe, it, expect, beforeEach } from "vitest";
import { OpfsDriver } from "../src/agent/fs-drivers/opfs";
import { installOpfsTestShim } from "./helpers/opfs-shim";
import { initOPFSStub, primeSyncHandle } from "../src/stubs/node-fs";  // or wherever they live

describe("OpfsDriver (sync)", () => {
  beforeEach(async () => {
    installOpfsTestShim();
    await initOPFSStub();
  });

  it("writeFileSync + readFileSync round-trips for paths under the mount", async () => {
    const drv = new OpfsDriver("/home/user/.pi");
    await primeSyncHandle(["home", "user", ".pi", "test.txt"]);
    drv.writeFileSync("test.txt", new TextEncoder().encode("hello"), {});
    const content = drv.readFileSync("test.txt", {});
    expect(new TextDecoder().decode(content)).toBe("hello");
  });

  it("existsSync reflects writeFileSync", () => {
    const drv = new OpfsDriver("/home/user/.pi");
    expect(drv.existsSync("missing.txt", {})).toBe(false);
  });

  // ... more tests for statSync, readdirSync, mkdirSync, unlinkSync
});
```

- [ ] **Step 4: Run the test (will fail until impl exists)**

```bash
npx vitest run tests/opfs-driver.test.ts
```

- [ ] **Step 5: Implement OpfsDriver as the adapter described in Step 2**

- [ ] **Step 6: Verify the test passes**

```bash
npx vitest run tests/opfs-driver.test.ts
```

- [ ] **Step 7: Verify the full unit suite still passes (no regression in existing node-fs.ts callers)**

```bash
npm test
```

Expected: all existing tests pass; `src/stubs/node-fs.ts` is unchanged so far (its sync exports still work as before).

- [ ] **Step 8: Commit**

```bash
git add src/agent/fs-drivers/opfs.ts tests/opfs-driver.test.ts
git commit -m "feat(mount): extract OpfsDriver from node-fs.ts (sync JS driver)"
```

### Task 3.2: Rewrite node-fs.ts as the layer-1 sync dispatcher

**Files:**
- Modify: `src/stubs/node-fs.ts`

After Task 3.1, `OpfsDriver` exists alongside the legacy `src/stubs/node-fs.ts`. This task replaces the legacy implementation with a thin sync dispatcher that consults the mount snapshot and dispatches to a registered JsFsDriverSync.

- [ ] **Step 1: Add the snapshot-aware dispatcher logic**

`node-fs.ts` keeps its existing exports (`readFileSync`, `writeFileSync`, `existsSync`, etc.) so pi-coding-agent's internal callers continue working without changes. Internally each call:

1. Normalizes + matches the path against the mount snapshot.
2. Checks the layer-1 dispatch policy (allows `js:opfs` only).
3. Looks up the matched JS sync driver from `JsDriverRegistry`.
4. Throws a clear error for non-OPFS paths.

```ts
// src/stubs/node-fs.ts (new shape)
//
// Layer-1 sync dispatcher. Pi-coding-agent and extensions call these sync APIs;
// the dispatcher consults the mount snapshot and routes to a registered
// JsFsDriverSync driver (currently only OpfsDriver at /home/user/.pi).

import type { Buffer } from "buffer";
import { matchMount, normalizePath } from "../agent/mount/path";
import { getMountSnapshot } from "../agent/mount/snapshot";
import { getJsDriverRegistry } from "../agent/mount/js-driver-registry";
import { LayerDispatchPolicy } from "../agent/mount/layer-policy";
import type { FsCallContext } from "../agent/mount/types";

// Layer-1 policy: only js:opfs is allowed at the sync layer in v1.
const LAYER1_POLICY = LayerDispatchPolicy.fromList("opfs-stub", ["js:opfs"]);

function dispatch(path: string) {
  const snapshot = getMountSnapshot();
  const { entry, rel } = matchMount(path, snapshot);
  const kind = entry.driver_kind === "js" ? `js:${entry.js_driver_id}` : entry.driver_kind;
  if (!LAYER1_POLICY.allows(kind)) {
    throw new Error(
      `path under mount '${entry.prefix}' (kind ${kind}) is not accessible from sync layer 1 — use the read tool to access this path`,
    );
  }
  if (entry.driver_kind !== "js") {
    throw new Error(
      `path under mount '${entry.prefix}' (kind ${kind}) cannot be served by sync layer 1: no sync interface available`,
    );
  }
  const driver = getJsDriverRegistry().getSync(entry.js_driver_id!);
  if (!driver) {
    throw new Error(
      `path under mount '${entry.prefix}' (kind ${kind}): no sync driver registered for ${entry.js_driver_id}`,
    );
  }
  return { driver, rel };
}

const CTX: FsCallContext = {};

export function readFileSync(path: string, _opts?: any): Uint8Array | string {
  const { driver, rel } = dispatch(path);
  const bytes = driver.readFileSync(rel, CTX);
  // ... handle encoding option (existing behavior)
  return bytes;
}

export function writeFileSync(path: string, content: string | Uint8Array, _opts?: any): void {
  const { driver, rel } = dispatch(path);
  const bytes = typeof content === "string" ? new TextEncoder().encode(content) : content;
  driver.writeFileSync(rel, bytes, CTX);
}

// ... similar for existsSync, statSync, readdirSync, mkdirSync, unlinkSync, appendFileSync

// Preserve boot-time helpers from the previous implementation.
// These remain global because they operate on the OPFS root, not a specific mount.
export { initOPFSStub, primeSyncHandle, drainWriteBuffer } from "../agent/fs-drivers/opfs";
```

Implementation details to preserve:
- The current `readFileSync` accepts `{ encoding: "utf-8" }` options and returns string when encoding is set, Uint8Array otherwise. Preserve this contract.
- The current `writeFileSync` accepts string or Uint8Array content. Preserve.
- The current `appendFileSync` works similarly to writeFileSync.
- Synthetic parent directory handling (per spec § 3.5): if the path is a strict prefix of one or more layer-1-allowed mounts but not a mount itself, `readdirSync` synthesizes entries for the child mounts. The `child_mounts` field of the snapshot has the data. For Plan B v1 with only one layer-1 mount (`/home/user/.pi`), this matters for paths like `/home/user` (synthesizes `.pi` entry) and `/home` (synthesizes `user`/`.pi` chain).
- Throwing the layer-1 error keeps the OLD semantics for paths NOT under any mount (typical "file not found" or similar). Look at the current behavior on non-existent paths and preserve it for the OPFS-mount-internal case.

- [ ] **Step 2: Construct `OpfsDriver` and register at worker boot**

Modify `src/agent/worker.ts`:

After the existing `await runOpfsMigrationWithLock();` and before the existing `await initOPFSStub();`, fetch the snapshot and register the OpfsDriver:

```ts
import { loadMountSnapshot, getMountSnapshot } from "./mount/snapshot";
import { JsDriverRegistry, setJsDriverRegistry } from "./mount/js-driver-registry";
import { OpfsDriver } from "./fs-drivers/opfs";

// After migration, before initOPFSStub:
await loadMountSnapshot();
const jsDrivers = new JsDriverRegistry();
const snapshot = getMountSnapshot();
const opfsEntry = snapshot.entries.find((e) => e.driver_kind === "js" && e.js_driver_id === "opfs");
if (!opfsEntry) {
  throw new Error("mount snapshot missing js:opfs entry — Plan B requires /home/user/.pi mount in Rust setup");
}
jsDrivers.registerSync("opfs", new OpfsDriver(opfsEntry.prefix));
jsDrivers.freeze();
setJsDriverRegistry(jsDrivers);
```

`setJsDriverRegistry` is a new module-level setter in `js-driver-registry.ts` so the dispatcher in node-fs.ts can access the registry without import cycles. Add it now:

```ts
// src/agent/mount/js-driver-registry.ts (additions)
let CURRENT: JsDriverRegistry | null = null;

export function setJsDriverRegistry(reg: JsDriverRegistry): void {
  CURRENT = reg;
}

export function getJsDriverRegistry(): JsDriverRegistry {
  if (!CURRENT) throw new Error("JsDriverRegistry not initialized — call setJsDriverRegistry at worker boot");
  return CURRENT;
}
```

- [ ] **Step 3: Register `/home/user/.pi` → `OpfsDriver` in Rust setup**

In `src-tauri/src/lib.rs`'s `.setup()` closure, add (after the existing `/` registration and before `freeze()`):

```rust
registry.register_js(
    "/home/user/.pi",
    "opfs",
    crate::mount::Capabilities::READ_WRITE,
).map_err(|e| Box::<dyn std::error::Error>::from(e))?;
```

- [ ] **Step 4: Run the full test suite**

```bash
npm test
```

Expected: PASS. Pi-coding-agent's internal `readFileSync` / `writeFileSync` on `/home/user/.pi/*` paths route via OpfsDriver and behave identically to today.

- [ ] **Step 5: Commit**

```bash
git add src/stubs/node-fs.ts src/agent/worker.ts src/agent/mount/js-driver-registry.ts src-tauri/src/lib.rs
git commit -m "refactor(fs): rewrite node-fs.ts as layer-1 sync dispatcher"
```

### Task 3.3: Add synthetic parent listing to layer-1 readdirSync

**Files:**
- Modify: `src/stubs/node-fs.ts`

Per spec § 3.5, `readdirSync` on a path that's a strict prefix of layer-1-allowed mounts should include the child mounts as synthetic directory entries.

- [ ] **Step 1: Add the synthetic-parent logic to readdirSync**

```ts
import type { DirEntry } from "../agent/mount/types";

export function readdirSync(path: string): string[] {
  const snapshot = getMountSnapshot();
  const normalized = normalizePath(path);

  // Collect synthetic entries from child_mounts.
  const synthetic: string[] = [];
  const children = snapshot.child_mounts[normalized] ?? [];
  for (const [segment, kind] of children) {
    if (LAYER1_POLICY.allows(kind)) {
      synthetic.push(segment);
    }
  }

  // Try to dispatch to a real driver for the path itself.
  try {
    const { driver, rel } = dispatch(path);
    const entries = driver.readdirSync(rel, CTX);
    // Union: real entries + synthetic entries. Real entries win on name conflicts.
    const realNames = new Set(entries.map((e) => e.name));
    const result = entries.map((e) => e.name);
    for (const s of synthetic) {
      if (!realNames.has(s)) result.push(s);
    }
    return result;
  } catch (err) {
    // Dispatch failed (likely policy denial). If we have synthetic entries, return them.
    if (synthetic.length > 0) return synthetic;
    throw err;
  }
}
```

This handles:
- `readdirSync("/home/user/.pi")` → real `OpfsDriver.readdirSync` (lists pi-coding-agent's session files etc.)
- `readdirSync("/home/user")` → synthetic [".pi"]
- `readdirSync("/")` → underlying mount's readdir (if `/` were `js:opfs` it'd serve; in Plan B it's `sandbox` and layer-1-disallowed, so it falls through). Adjust the logic if the spec calls for unioning even when the underlying mount is policy-denied.

Per spec § 3.5: "If the underlying call returns NotFound but filtered synthetic entries exist, return just the synthetic entries (no error). Other underlying errors propagate." The catch-block above handles this.

- [ ] **Step 2: Add tests for synthetic parents**

Append to `tests/opfs-driver.test.ts` (or create `tests/node-fs-synthetic-parents.test.ts`):

```ts
import { readdirSync } from "../src/stubs/node-fs";

describe("layer-1 synthetic parent directories", () => {
  beforeEach(async () => {
    installOpfsTestShim();
    await initOPFSStub();
    // Set up snapshot + registry with /home/user/.pi mount.
    // ... (use a fixture snapshot for testing)
  });

  it("readdirSync('/home/user') returns ['.pi'] when /home/user/.pi is mounted", () => {
    expect(readdirSync("/home/user")).toContain(".pi");
  });

  it("readdirSync('/home/user/.pi') returns real OPFS entries", () => {
    // ... write a file, then readdir
  });
});
```

The fixture snapshot setup depends on how `setMountSnapshot` is exposed (for tests). If there isn't a setter, add one in `src/agent/mount/snapshot.ts`:

```ts
export function setMountSnapshotForTests(snapshot: MountSnapshot): void {
  SNAPSHOT = freezeDeep(snapshot);
}
```

Gate with a process-env-check if you want to limit production exposure.

- [ ] **Step 3: Run tests**

```bash
npx vitest run tests/opfs-driver.test.ts
npm test
```

Both must pass.

- [ ] **Step 4: Commit**

```bash
git add src/stubs/node-fs.ts tests/opfs-driver.test.ts src/agent/mount/snapshot.ts
git commit -m "feat(mount): layer-1 readdirSync synthesizes child mount entries"
```

### Task 3.4: Phase 3 Android verification

**Files:** none.

This phase touches the worker's layer-1 OPFS path that pi-coding-agent uses constantly. Mandatory Android verification per AGENTS.md.

- [ ] **Step 1: Ensure emulator is running**

```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

- [ ] **Step 2: Run the Android bash spec**

```bash
npm run test:android:bash
```

Expected: PASS — bash exercises both layer-1 (OPFS for extension loading) and layer-3 (WASI for command execution).

- [ ] **Step 3: Run the full Android suite**

```bash
npm run test:android
```

Expected: PASS — particularly the session-persistence + extension-loading specs that exercise OPFS roundtrips.

---

## Phase 4 — WASI dispatcher uses the mount registry

Goal: `wasi-fs-tauri.ts` consults the mount snapshot for all path-based syscalls (`path_open`, `path_filestat_get`, `path_create_directory`, etc.). The hardcoded `/work` / `/tmp` checks go away. `/work` ceases to exist — paths under `/` resolve to `SandboxDriver`. `/tmp` becomes a `js:memfs` mount served by a new `MemFsDriver` (a `JsFsDriver` async impl wrapping the existing per-process `MemFsRoot`).

### Task 4.1: Implement MemFsDriver

**Files:**
- Create: `src/agent/fs-drivers/memfs.ts`
- Create: `tests/memfs-driver.test.ts`

The existing `MemFsRoot` in `src/agent/wasi-fs-memfs.ts` already implements per-process state with `resolve` / `create` / `remove` / `list` methods on a tree of `MemFsEntry`. MemFsDriver wraps an instance per `ctx.processId`.

- [ ] **Step 1: Write the failing test**

```ts
// tests/memfs-driver.test.ts
import { describe, it, expect } from "vitest";
import { MemFsDriver } from "../src/agent/fs-drivers/memfs";

describe("MemFsDriver", () => {
  it("per-process state: two processIds see different files", async () => {
    const drv = new MemFsDriver();
    await drv.writeFile("foo.txt", new TextEncoder().encode("p1"), { processId: 1 });
    await drv.writeFile("foo.txt", new TextEncoder().encode("p2"), { processId: 2 });
    const c1 = await drv.readFile("foo.txt", { processId: 1 });
    const c2 = await drv.readFile("foo.txt", { processId: 2 });
    expect(new TextDecoder().decode(c1)).toBe("p1");
    expect(new TextDecoder().decode(c2)).toBe("p2");
  });

  it("missing processId throws", async () => {
    const drv = new MemFsDriver();
    await expect(drv.readFile("foo.txt", {})).rejects.toThrow(/MemFS only addressable from WASI processes/);
  });

  it("evict releases per-process state", async () => {
    const drv = new MemFsDriver();
    await drv.writeFile("foo.txt", new TextEncoder().encode("hi"), { processId: 1 });
    drv.evictProcess(1);
    await expect(drv.readFile("foo.txt", { processId: 1 })).rejects.toThrow(/not found/i);
  });
});
```

- [ ] **Step 2: Run, verify fails**

```bash
npx vitest run tests/memfs-driver.test.ts
```

- [ ] **Step 3: Implement**

```ts
// src/agent/fs-drivers/memfs.ts
import type { JsFsDriver } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";
import { MemFsRoot, type MemFsFile } from "../wasi-fs-memfs";

export class MemFsDriver implements JsFsDriver {
  readonly kind = "memfs";
  readonly capabilities: Capabilities = { readable: true, writable: true };

  private readonly states = new Map<number, MemFsRoot>();

  private getState(ctx: FsCallContext): MemFsRoot {
    if (ctx.processId == null) {
      throw new Error("MemFS only addressable from WASI processes (ctx.processId missing)");
    }
    let state = this.states.get(ctx.processId);
    if (!state) {
      state = new MemFsRoot();
      this.states.set(ctx.processId, state);
    }
    return state;
  }

  evictProcess(processId: number): void {
    this.states.delete(processId);
  }

  async readFile(rel: string, ctx: FsCallContext): Promise<Uint8Array> {
    const state = this.getState(ctx);
    const absPath = "/" + rel;
    const entry = state.resolve(absPath);
    if (!entry) throw new Error(`ENOENT: ${absPath}`);
    if (entry.kind !== "file") throw new Error(`EISDIR: ${absPath}`);
    return (entry as MemFsFile).contents;
  }

  async writeFile(rel: string, content: Uint8Array, ctx: FsCallContext): Promise<void> {
    const state = this.getState(ctx);
    const absPath = "/" + rel;
    const entry = state.create(absPath, "file") as MemFsFile;
    entry.contents = content;
    entry.mtimeMs = Date.now();
  }

  async exists(rel: string, ctx: FsCallContext): Promise<boolean> {
    return this.getState(ctx).resolve("/" + rel) !== undefined;
  }

  async stat(rel: string, ctx: FsCallContext): Promise<FileStats> {
    const entry = this.getState(ctx).resolve("/" + rel);
    if (!entry) throw new Error(`ENOENT: /${rel}`);
    return {
      is_file: entry.kind === "file",
      is_dir: entry.kind === "dir",
      size: entry.kind === "file" ? (entry as MemFsFile).contents.byteLength : 0,
      modified_ms: entry.mtimeMs,
    };
  }

  async readdir(rel: string, ctx: FsCallContext): Promise<DirEntry[]> {
    const absPath = rel ? "/" + rel : "/";
    const items = this.getState(ctx).list(absPath);
    return items.map(([name, entry]) => ({
      name,
      is_file: entry.kind === "file",
      is_dir: entry.kind === "dir",
      size: entry.kind === "file" ? (entry as MemFsFile).contents.byteLength : 0,
    }));
  }

  async mkdir(rel: string, ctx: FsCallContext): Promise<void> {
    this.getState(ctx).create("/" + rel, "dir");
  }

  async unlink(rel: string, ctx: FsCallContext): Promise<void> {
    this.getState(ctx).remove("/" + rel);
  }
}
```

The exact method signatures of `MemFsRoot` may differ — read `src/agent/wasi-fs-memfs.ts` first to confirm `resolve` / `create` / `remove` / `list` exist with the expected shapes. Adapt as needed.

- [ ] **Step 4: Run, verify passes**

```bash
npx vitest run tests/memfs-driver.test.ts
```

- [ ] **Step 5: Commit**

```bash
git add src/agent/fs-drivers/memfs.ts tests/memfs-driver.test.ts
git commit -m "feat(mount): add MemFsDriver wrapping per-process MemFsRoot"
```

### Task 4.2: Register MemFs in Rust + worker

**Files:**
- Modify: `src-tauri/src/lib.rs` (add `/tmp` mount)
- Modify: `src/agent/worker.ts` (register memfs driver in JsDriverRegistry)

- [ ] **Step 1: Rust mount registration**

In `src-tauri/src/lib.rs`'s `.setup()` closure, alongside the existing OPFS and bundled_resources registrations:

```rust
registry.register_js(
    "/tmp",
    "memfs",
    crate::mount::Capabilities::READ_WRITE,
).map_err(|e| Box::<dyn std::error::Error>::from(e))?;
```

- [ ] **Step 2: Worker registration**

In `src/agent/worker.ts`, where Task 3.2 already added OpfsDriver to the JsDriverRegistry, add MemFsDriver too:

```ts
import { MemFsDriver } from "./fs-drivers/memfs";

// After registering opfs driver, before .freeze():
const memfsDriver = new MemFsDriver();
jsDrivers.registerAsync("memfs", memfsDriver);
```

Save a reference to the driver (e.g. expose via a module-level variable) so the WASI process cleanup path (next task) can call `memfsDriver.evictProcess(pid)`.

- [ ] **Step 3: cargo check + npm run build + npm test**

All three must pass.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/lib.rs src/agent/worker.ts
git commit -m "feat(mount): register /tmp → MemFsDriver in Rust + worker"
```

### Task 4.3: Replace WASI dispatch with snapshot-driven dispatcher

**Files:**
- Modify: `src/agent/wasi-fs-tauri.ts`
- Modify: `src/agent/wasi-fs-memfs.ts` (the legacy /tmp dispatch — most of it gets removed)

This is the biggest change in Phase 4. `wasi-fs-tauri.ts` currently has hardcoded checks like:

```ts
if (absPath === "/tmp" || absPath.startsWith("/tmp/")) { /* MemFS-backed */ }
if (absPath === "/work" || absPath.startsWith("/work/")) { /* Tauri fs_bridge */ }
```

Replace with `LayerDispatcher` from Plan A. The dispatcher already routes JS drivers locally and Rust drivers via invoke.

- [ ] **Step 1: Construct a layer-3 dispatcher at worker boot**

In `src/agent/worker.ts`:

```ts
import { LayerDispatcher } from "./mount/layer-dispatcher";
import { LayerDispatchPolicy } from "./mount/layer-policy";
import { invoke } from "@tauri-apps/api/core";

// After jsDrivers is constructed + frozen:
const wasiDispatcher = new LayerDispatcher(
  snapshot,
  LayerDispatchPolicy.layer3V1(),
  jsDrivers,
  invoke,
);
```

Then pass `wasiDispatcher` into `wasi-fs-tauri.ts` somehow. The existing code structure may expect an `InvokeFn` parameter — extend to accept the dispatcher instead, or expose the dispatcher via a setter `setWasiDispatcher(d)` that the WASI imports can read at runtime.

The cleanest pattern given the existing code: add a setter in `wasi-fs-tauri.ts` (e.g. `registerWasiDispatcher(d)`) called from worker.ts. The dispatcher is referenced by all the syscall handlers within `wasi-fs-tauri.ts`.

- [ ] **Step 2: Rewrite syscall handlers to use the dispatcher**

For each WASI syscall that takes a path (path_open, path_filestat_get, path_create_directory, path_unlink_file, path_readlink, fd_readdir, fd_read, fd_write, fd_close where work-files are involved):

- Construct `FsCallContext { processId }` from `getProcessState().pid`.
- Call the dispatcher's async method (`stat`, `readFile`, `writeFile`, `mkdir`, `unlink`, `readdir`, `exists`).
- Wait via the JSPI Suspending wrapper (existing pattern).
- Translate the result/error to WASI errno.

The dispatcher already handles policy enforcement and routing. The WASI code simplifies significantly.

For the file-descriptor model: WASI fds for files-on-disk used to be tagged with `"work-file"` or `"preopen-dir"` kinds in `ps.fdTable`. With the dispatcher, work-files are not special — they're just paths the dispatcher routes through `fs_read_file` / `fs_write_file` on Rust. The fd entries can simplify to just `(absolutePath, offset)` for files, no kind tag needed for /work vs /tmp.

Decide whether to migrate the fd-kind model incrementally (keep `work-file` + `preopen-dir` + `pipe` + `memfs-file` distinctions but route reads/writes through the dispatcher) or fully (eliminate the work-file/memfs-file distinction). Incremental is safer.

- [ ] **Step 3: Migrate test paths from /work to /**

Tests in `tests/wasi-fs-impl.test.ts` and `tests/android/bash.spec.ts` may use `/work/foo.txt` paths. Update to use `/foo.txt` (which now resolves via `SandboxDriver`) — this is the unified namespace. Verify the tests still pass after path changes.

Also update the WASI preopen directory list. The old code preopens both `/work` and `/tmp` as fds 3 and 4 (or similar) at process start. With `/work` gone, preopen `/` instead. `/tmp` stays.

- [ ] **Step 4: Wire WASI process exit to evict MemFs state**

In `src/agent/wasi-process-table.ts` (or wherever process exit/cleanup happens), call `memfsDriver.evictProcess(pid)` on process termination.

- [ ] **Step 5: Run tests**

```bash
npm test
npm run test:e2e
```

Both must pass. WASI-related tests may need substantial updates given the /work → / migration.

- [ ] **Step 6: Commit**

```bash
git add src/agent/wasi-fs-tauri.ts src/agent/wasi-fs-memfs.ts src/agent/wasi-process-table.ts src/agent/worker.ts tests/wasi-fs-impl.test.ts tests/android/bash.spec.ts
git commit -m "refactor(wasi): dispatch via mount registry; remove /work; mount /tmp as js:memfs"
```

### Task 4.4: Phase 4 Android verification

**Files:** none.

The WASI changes are the highest-risk in Plan B — they touch the bash subshell path which runs on real Android WebView with JSPI. Mandatory verification.

- [ ] **Step 1: Run the Android bash spec**

```bash
npm run test:android:bash
```

Expected: PASS. The /work → / migration means previously-passing tests like `echo > /work/test.txt` are now `echo > /test.txt` (and the test source was updated in Task 4.3).

- [ ] **Step 2: Run the full Android suite**

```bash
npm run test:android
```

Expected: PASS.

---

## Final verification — Plan B complete

- [ ] **Run the full test suite**

```bash
npm test && npm run test:e2e && (cd src-tauri && cargo test --lib)
```

- [ ] **Run the Android suite**

```bash
npm run test:android
```

- [ ] **Type-check the build**

```bash
npm run build
```

- [ ] **Inspect commits**

```bash
git log --oneline $(git merge-base HEAD main)..HEAD
```

After Plan B, all three filesystem layers (layer-1 OPFS stub, layer-2 read-tool adapter, layer-3 WASI) consult the same mount registry. The namespace is unified: `/home/user/.pi/*` is OPFS-served everywhere (layer-1 sync, denied at layer-2/3 per v1 policy), `/tmp/*` is MemFs per-process WASI-only, `/assets/pi-coding-agent/*` is bundled docs, and everything else is the sandbox at `/`.

---

## Notes for the executor

- **The OpfsDriver extraction in Task 3.1 is the riskiest task.** The current node-fs.ts has subtle invariants around the sync handle pool (when handles are primed vs evicted), the shadow tree (when entries are written), and the deferred-write buffer (when flushed). Read the file's top-of-file comments carefully. If you're uncertain whether your refactor preserves an invariant, ADD A TEST FIRST that exercises the existing behavior, then ensure your refactor keeps it green.

- **Snapshot-availability ordering matters.** `node-fs.ts`'s dispatcher needs the snapshot. The snapshot is fetched from Rust via `invoke("list_mounts")`, which is async. But `readFileSync` etc. are SYNC. Solution: fetch the snapshot at worker boot (`await loadMountSnapshot()`) BEFORE any code calls `readFileSync`. If you find a code path that calls `readFileSync` before snapshot load, that's a worker boot ordering bug — fix at the call site, don't make the snapshot fetch sync.

- **Don't accidentally serialize MemFs across processes.** The existing wasi-fs-memfs.ts has `serialize` / `restore` methods used by pipe/spawn to transfer MemFs state from parent to child. Those should keep working with MemFsDriver because the snapshot data structure is unchanged — only its accessor (driver vs direct) changed. Verify by running the pipe tests.

- **Worker boot order is sensitive (per AGENTS.md):** process-shim → worker-tauri-proxy → llm-fetch → migration → snapshot fetch → JS driver registration → initOPFSStub → primeSyncHandle → rest of boot. Don't reorder.

- **Plan A's L1-policy in node-fs.ts excludes `bundled_resources`.** That's correct in v1: pi-coding-agent never reads from `/assets/pi-coding-agent`, only the agent's tool channel does. If pi-coding-agent ever needs sync access to bundled resources, add `"bundled_resources"` to the layer-1 policy — but only after verifying a sync `BundledResourcesDriver` interface (which would require a separate driver or include_bytes table accessor exposed to JS).

- **No `tsc -b`.** Use `npm run build`.
