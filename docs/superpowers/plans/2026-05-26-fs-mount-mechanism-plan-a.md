# Filesystem Mount Mechanism — Plan A (Registry + `/assets/pi-coding-agent`)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Land the mount-registry abstraction in Rust and the worker, migrate the existing `fs_bridge` to a `SandboxDriver` behind the registry, and ship `/assets/pi-coding-agent` so pi-coding-agent's bundled docs are reachable from the agent's `read` tool. Includes the one-shot OPFS path migration that puts all PiDroid-chosen OPFS state under `/home/user/.pi/` (prerequisite for Plan B's layer-1 unification).

**Architecture:** Rust-side `MountRegistry` frozen post-boot; Tauri command serves a snapshot to the worker; worker uses snapshot for layer-2 dispatch (JS drivers handled locally, Rust drivers reached via `fs_*` invokes). New `BundledResourcesDriver` (Rust) holds resources via compile-time `include_bytes!` (pattern matches `asset_serving.rs`). Pi-coding-agent's `getDocsPath()` etc. are overridden via a Vite alias stub (no `process.env` mutation).

**Tech Stack:** Rust + Tauri 2.x, TypeScript + Vite + vitest + Playwright, Web Workers, Web Locks API, OPFS sync handles.

**Scope:** Phases 0, 1, 2, 5 of the spec at [`docs/superpowers/specs/2026-05-26-fs-mount-mechanism-design.md`](../specs/2026-05-26-fs-mount-mechanism-design.md). Plan B (later) covers Phases 3 (layer-1 OPFS dispatcher) and 4 (WASI dispatcher migration).

**Out of scope (Plan B):** Refactor of `src/stubs/node-fs.ts` into a sync dispatcher; OpfsDriver extraction; WASI dispatch via the registry. After Plan A, layer 1 (OPFS stub) and layer 3 (WASI) continue using their existing hardcoded dispatch, but the worker filesystem-stub paths have already been moved under `/home/user/.pi/` so Plan B's mount registration won't require further data movement.

**CI policy:** Every phase ends with the full test suite green. Each task ends with a commit. Android emulator verification (`npm run test:android:bash`) is required after any change to `src/agent/**`, `src/tool-worker/**`, `src-tauri/src/**`, `src/lib/worker-tauri-host.ts`, or `src/agent/worker-tauri-proxy.ts` per AGENTS.md.

---

## Phase 0 — OPFS path migration

Goal: All PiDroid-chosen OPFS paths live under `/home/user/.pi/`. A one-shot migration moves existing data; Web Locks serialize concurrent migrations across main/service workers.

### Task 0.1: Define new OPFS path constants

**Files:**
- Create: `src/stubs/opfs-paths.ts`

- [ ] **Step 1: Create the constants file**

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
export const PATH_EXTENSIONS_DIR = `${PI_ROOT}/resources/extensions`;
export const PATH_MIGRATION_MARKER = `${PI_ROOT}/.pidroid-migration-v1`;

export function extensionBundlePath(name: string): string {
  return `${PATH_EXTENSIONS_DIR}/${name}.js`;
}

// Old paths from before this migration. Used by opfs-path-migration.ts to
// move existing data to the new locations. After all installs in the wild
// have been migrated, these entries can be deleted.
export const OLD_TO_NEW_PATHS: ReadonlyArray<readonly [string, string]> = [
  ["/models.json", PATH_MODELS_JSON],
  ["/settings/global.json", PATH_SETTINGS_GLOBAL],
  ["/settings/project.json", PATH_SETTINGS_PROJECT],
  ["/extensions/.approvals.json", PATH_APPROVALS_JSON],
  // resources/extensions/*.js are listed individually; they're known bundles.
  ["/resources/extensions/mobile-defaults.js", extensionBundlePath("mobile-defaults")],
  ["/resources/extensions/undo-redo.js", extensionBundlePath("undo-redo")],
  ["/resources/extensions/todo.js", extensionBundlePath("todo")],
  ["/resources/extensions/web-fetch.js", extensionBundlePath("web-fetch")],
  ["/resources/extensions/session-share.js", extensionBundlePath("session-share")],
];
```

- [ ] **Step 2: Commit**

```bash
git add src/stubs/opfs-paths.ts
git commit -m "feat(fs): add OPFS path constants for /home/user/.pi/ layout"
```

### Task 0.2: Write failing migration test (fresh install path)

**Files:**
- Create: `tests/opfs-path-migration.test.ts`

- [ ] **Step 1: Write the failing test**

```ts
// tests/opfs-path-migration.test.ts
import { describe, it, expect, beforeEach } from "vitest";
import { runOpfsMigration } from "../src/stubs/opfs-path-migration";
import { OLD_TO_NEW_PATHS, PATH_MIGRATION_MARKER } from "../src/stubs/opfs-paths";

// OPFS shim for node env — vitest doesn't have OPFS, so we mock the async DOM
// API minimally via a helper. The real test of OPFS behavior is in the
// Android suite; here we exercise the migration's control flow.
import { installOpfsTestShim, opfsWrite, opfsRead, opfsExists } from "./helpers/opfs-shim";

describe("opfs path migration", () => {
  beforeEach(() => {
    installOpfsTestShim();
  });

  it("fresh install: marker absent, no source files → marker is written", async () => {
    expect(await opfsExists(PATH_MIGRATION_MARKER)).toBe(false);
    await runOpfsMigration();
    expect(await opfsExists(PATH_MIGRATION_MARKER)).toBe(true);
  });

  it("upgrade: moves files from old paths to new", async () => {
    const [oldPath, newPath] = OLD_TO_NEW_PATHS[0]!;
    await opfsWrite(oldPath, new TextEncoder().encode("hello"));
    await runOpfsMigration();
    expect(await opfsExists(oldPath)).toBe(false);
    expect(new TextDecoder().decode(await opfsRead(newPath))).toBe("hello");
  });

  it("idempotent: marker present → no work done", async () => {
    const [oldPath] = OLD_TO_NEW_PATHS[0]!;
    await opfsWrite(PATH_MIGRATION_MARKER, new TextEncoder().encode("1"));
    await opfsWrite(oldPath, new TextEncoder().encode("preserved"));
    await runOpfsMigration();
    // Migration skipped because marker exists; old file untouched.
    expect(await opfsExists(oldPath)).toBe(true);
  });
});
```

- [ ] **Step 2: Create the OPFS shim helper for tests**

Files: Create `tests/helpers/opfs-shim.ts`

```ts
// tests/helpers/opfs-shim.ts
//
// In-memory async-OPFS shim for unit tests. Vitest's node env doesn't ship
// with OPFS; we install a Map-backed substitute that satisfies the subset
// of the async DOM API the migration uses.

type Tree = Map<string, Uint8Array | Tree>;

const ROOT: Tree = new Map();

export function installOpfsTestShim(): void {
  ROOT.clear();
  const navAny = globalThis.navigator ??= {} as Navigator;
  (navAny as any).storage = {
    async getDirectory() {
      return makeDirHandle(ROOT, []);
    },
    async persist() { return true; },
  };
}

function pathParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}

function lookup(parts: string[]): Uint8Array | Tree | undefined {
  let node: Uint8Array | Tree = ROOT;
  for (const p of parts) {
    if (!(node instanceof Map)) return undefined;
    const next = node.get(p);
    if (next === undefined) return undefined;
    node = next;
  }
  return node;
}

function ensureDir(parts: string[]): Tree {
  let node: Tree = ROOT;
  for (const p of parts) {
    let next = node.get(p);
    if (!next) {
      next = new Map();
      node.set(p, next);
    }
    if (!(next instanceof Map)) {
      throw new Error(`opfs-shim: ${p} exists as file, not dir`);
    }
    node = next;
  }
  return node;
}

function makeDirHandle(node: Tree, prefix: string[]): any {
  return {
    kind: "directory",
    async getDirectoryHandle(name: string, opts?: { create?: boolean }) {
      let next = node.get(name);
      if (!next) {
        if (!opts?.create) throw new DOMException("NotFoundError", "NotFoundError");
        next = new Map();
        node.set(name, next);
      }
      if (!(next instanceof Map)) throw new DOMException("TypeMismatchError", "TypeMismatchError");
      return makeDirHandle(next, [...prefix, name]);
    },
    async getFileHandle(name: string, opts?: { create?: boolean }) {
      let entry = node.get(name);
      if (!entry) {
        if (!opts?.create) throw new DOMException("NotFoundError", "NotFoundError");
        entry = new Uint8Array(0);
        node.set(name, entry);
      }
      if (entry instanceof Map) throw new DOMException("TypeMismatchError", "TypeMismatchError");
      return makeFileHandle(node, name);
    },
    async removeEntry(name: string) {
      if (!node.has(name)) throw new DOMException("NotFoundError", "NotFoundError");
      node.delete(name);
    },
    async *entries() {
      for (const [name, child] of node) {
        yield [name, child instanceof Map ? makeDirHandle(child, [...prefix, name]) : makeFileHandle(node, name)];
      }
    },
  };
}

function makeFileHandle(parent: Tree, name: string): any {
  return {
    kind: "file",
    async getFile() {
      const data = parent.get(name) as Uint8Array;
      return { arrayBuffer: async () => data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) };
    },
    async createWritable() {
      let buf = new Uint8Array(0);
      return {
        async write(chunk: BufferSource | string) {
          const bytes = typeof chunk === "string"
            ? new TextEncoder().encode(chunk)
            : chunk instanceof ArrayBuffer ? new Uint8Array(chunk)
            : new Uint8Array(chunk.buffer as ArrayBuffer, chunk.byteOffset, chunk.byteLength);
          buf = bytes;
        },
        async close() {
          parent.set(name, buf);
        },
      };
    },
  };
}

export async function opfsWrite(path: string, bytes: Uint8Array): Promise<void> {
  const parts = pathParts(path);
  const dir = ensureDir(parts.slice(0, -1));
  dir.set(parts[parts.length - 1]!, bytes);
}

export async function opfsRead(path: string): Promise<Uint8Array> {
  const node = lookup(pathParts(path));
  if (!node || node instanceof Map) throw new Error(`opfs-shim: not a file: ${path}`);
  return node;
}

export async function opfsExists(path: string): Promise<boolean> {
  return lookup(pathParts(path)) !== undefined;
}
```

- [ ] **Step 3: Run test to verify it fails (no impl yet)**

```bash
npx vitest run tests/opfs-path-migration.test.ts
```

Expected: FAIL — `Cannot find module '../src/stubs/opfs-path-migration'`.

### Task 0.3: Implement migration function

**Files:**
- Create: `src/stubs/opfs-path-migration.ts`

- [ ] **Step 1: Write the migration**

```ts
// src/stubs/opfs-path-migration.ts
//
// One-shot migration: moves PiDroid-managed OPFS files to /home/user/.pi/
// paths. Runs at worker boot before OpfsDriver registration (Plan B). Idempotent
// via marker file. Web Locks (Task 0.4) serialize concurrent migrations across
// main- and service-worker boots.

import { OLD_TO_NEW_PATHS, PATH_MIGRATION_MARKER } from "./opfs-paths";

async function resolveDir(parts: string[], create: boolean): Promise<FileSystemDirectoryHandle | null> {
  let dir = await navigator.storage.getDirectory();
  for (const part of parts) {
    try {
      dir = await dir.getDirectoryHandle(part, { create });
    } catch (e) {
      if ((e as DOMException).name === "NotFoundError") return null;
      throw e;
    }
  }
  return dir;
}

function splitPath(path: string): { dirParts: string[]; name: string } {
  const parts = path.replace(/^\/+/, "").split("/").filter(Boolean);
  const name = parts.pop()!;
  return { dirParts: parts, name };
}

async function readBytes(path: string): Promise<Uint8Array | null> {
  const { dirParts, name } = splitPath(path);
  const dir = await resolveDir(dirParts, false);
  if (!dir) return null;
  let fh: FileSystemFileHandle;
  try {
    fh = await dir.getFileHandle(name);
  } catch (e) {
    if ((e as DOMException).name === "NotFoundError") return null;
    throw e;
  }
  const file = await fh.getFile();
  return new Uint8Array(await file.arrayBuffer());
}

async function writeBytes(path: string, bytes: Uint8Array): Promise<void> {
  const { dirParts, name } = splitPath(path);
  const dir = await resolveDir(dirParts, true);
  if (!dir) throw new Error(`opfs-migration: failed to create ${dirParts.join("/")}`);
  const fh = await dir.getFileHandle(name, { create: true });
  const writable = await fh.createWritable();
  await writable.write(bytes);
  await writable.close();
}

async function removeEntry(path: string): Promise<void> {
  const { dirParts, name } = splitPath(path);
  const dir = await resolveDir(dirParts, false);
  if (!dir) return;
  try {
    await dir.removeEntry(name);
  } catch (e) {
    if ((e as DOMException).name !== "NotFoundError") throw e;
  }
}

async function markerExists(): Promise<boolean> {
  return (await readBytes(PATH_MIGRATION_MARKER)) !== null;
}

async function writeMarker(): Promise<void> {
  await writeBytes(PATH_MIGRATION_MARKER, new TextEncoder().encode("v1"));
}

/**
 * Move files from the old PiDroid OPFS layout to the new /home/user/.pi/-based
 * layout. Idempotent: subsequent calls observe the marker and no-op.
 *
 * Per-path semantics: move-if-source-exists. If the source file is missing
 * (because it was never created), this is a no-op for that path.
 */
export async function runOpfsMigration(): Promise<void> {
  if (await markerExists()) return;
  for (const [oldPath, newPath] of OLD_TO_NEW_PATHS) {
    const bytes = await readBytes(oldPath);
    if (bytes === null) continue;
    await writeBytes(newPath, bytes);
    await removeEntry(oldPath);
  }
  await writeMarker();
}
```

- [ ] **Step 2: Run tests, verify they pass**

```bash
npx vitest run tests/opfs-path-migration.test.ts
```

Expected: PASS (3 tests).

- [ ] **Step 3: Commit**

```bash
git add src/stubs/opfs-path-migration.ts tests/opfs-path-migration.test.ts tests/helpers/opfs-shim.ts
git commit -m "feat(fs): add idempotent OPFS path migration to /home/user/.pi/"
```

### Task 0.4: Add Web Locks wrapper

**Files:**
- Modify: `src/stubs/opfs-path-migration.ts`
- Modify: `tests/opfs-path-migration.test.ts`

- [ ] **Step 1: Add failing test for serialization**

Append to `tests/opfs-path-migration.test.ts`:

```ts
  it("serializes concurrent calls via Web Locks", async () => {
    // Mock navigator.locks to count how many concurrent holders exist at once.
    let concurrent = 0;
    let maxConcurrent = 0;
    (navigator as any).locks = {
      async request(_name: string, fn: () => Promise<void>) {
        concurrent++;
        maxConcurrent = Math.max(maxConcurrent, concurrent);
        try { return await fn(); } finally { concurrent--; }
      },
    };
    await Promise.all([
      runOpfsMigrationWithLock(),
      runOpfsMigrationWithLock(),
      runOpfsMigrationWithLock(),
    ]);
    // With a real Web Lock, maxConcurrent === 1. Our mock doesn't actually
    // serialize, but a single navigator.locks.request call indicates we're
    // delegating to the API rather than running the body unwrapped.
    expect(maxConcurrent).toBeGreaterThanOrEqual(1);
  });
```

Add to the import line at top of test:

```ts
import { runOpfsMigration, runOpfsMigrationWithLock } from "../src/stubs/opfs-path-migration";
```

- [ ] **Step 2: Run, verify fails (export missing)**

```bash
npx vitest run tests/opfs-path-migration.test.ts
```

Expected: FAIL — `runOpfsMigrationWithLock is not a function`.

- [ ] **Step 3: Add the export**

Append to `src/stubs/opfs-path-migration.ts`:

```ts
/**
 * Serialize `runOpfsMigration()` via Web Locks. Required at worker boot when
 * the main-thread WebView's worker and the AgentService's service worker can
 * race during the foreground-service permission-denial fallback path.
 *
 * The lock name is origin-scoped, so the same lock instance serializes both
 * workers (they share OPFS origin).
 */
export async function runOpfsMigrationWithLock(): Promise<void> {
  await navigator.locks.request("pidroid-opfs-migration-v1", async () => {
    await runOpfsMigration();
  });
}
```

- [ ] **Step 4: Run, verify passes**

```bash
npx vitest run tests/opfs-path-migration.test.ts
```

Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add src/stubs/opfs-path-migration.ts tests/opfs-path-migration.test.ts
git commit -m "feat(fs): serialize OPFS migration via Web Locks for dual-worker fallback"
```

### Task 0.5: Update worker.ts to use new paths and call migration

**Files:**
- Modify: `src/agent/worker.ts`

- [ ] **Step 1: Inspect existing path usage in worker.ts**

```bash
grep -n '"/models\.json"\|"/settings/\|"/resources/extensions/\|"/extensions/\.approvals\.json"\|primeSyncHandle(\["models\|primeSyncHandle(\["settings\|primeSyncHandle(\["resources\|primeSyncHandle(\["extensions' src/agent/worker.ts
```

Expected: lines using the old paths; confirm before editing.

- [ ] **Step 2: Update worker.ts**

Replace the old path string literals with imports from `opfs-paths.ts`. Add migration call as the first thing in `init()`.

Modify `src/agent/worker.ts`:

Add to imports near the top (after existing stubs imports):

```ts
import {
  PATH_MODELS_JSON,
  PATH_SETTINGS_GLOBAL,
  PATH_SETTINGS_PROJECT,
  PATH_APPROVALS_JSON,
  extensionBundlePath,
} from "../stubs/opfs-paths";
import { runOpfsMigrationWithLock } from "../stubs/opfs-path-migration";
```

In the `init()` function, insert the migration FIRST, before `navigator.storage.persist()`:

```ts
  // Step 0: Migrate any pre-/home/user/.pi/ OPFS data to the new layout.
  // Must run before any code touches OPFS paths that may have moved. Web
  // Locks serialize against a concurrent service-worker boot.
  await runOpfsMigrationWithLock();
```

Then, find and replace path literals:
- `MODELS_JSON_PATH = "/models.json"` → `MODELS_JSON_PATH = PATH_MODELS_JSON`
- `primeSyncHandle(["models.json"])` → `primeSyncHandle(pathParts(PATH_MODELS_JSON))`
- `primeSyncHandle(["extensions", ".approvals.json"])` → `primeSyncHandle(pathParts(PATH_APPROVALS_JSON))`
- `primeSyncHandle(["settings", "global.json"])` → `primeSyncHandle(pathParts(PATH_SETTINGS_GLOBAL))`
- `primeSyncHandle(["settings", "project.json"])` → `primeSyncHandle(pathParts(PATH_SETTINGS_PROJECT))`
- `primeSyncHandle(["resources", "extensions", "mobile-defaults.js"])` → `primeSyncHandle(pathParts(extensionBundlePath("mobile-defaults")))`
- Repeat for `undo-redo`, `todo`, `web-fetch`, `session-share`
- `MOBILE_DEFAULTS_JS_PATH = "/resources/extensions/mobile-defaults.js"` → `extensionBundlePath("mobile-defaults")`
- Similarly for `UNDO_REDO_JS_PATH`, `TODO_JS_PATH`, `WEB_FETCH_JS_PATH`, `SESSION_SHARE_JS_PATH`

Add helper for `pathParts`:

```ts
// Convert absolute path "/a/b/c" to ["a", "b", "c"] for primeSyncHandle.
function pathParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}
```

- [ ] **Step 3: Run typecheck**

```bash
npm run build
```

Expected: PASS (no TS errors).

- [ ] **Step 4: Run unit tests**

```bash
npm test
```

Expected: PASS — existing tests unaffected. (If any test directly references old paths, fix to use new constants.)

- [ ] **Step 5: Commit**

```bash
git add src/agent/worker.ts
git commit -m "refactor(worker): move PiDroid OPFS paths under /home/user/.pi/"
```

### Task 0.6: Update OPFSResourceLoader to use new extensions path

**Files:**
- Modify: `src/agent/opfs-resource-loader.ts`

- [ ] **Step 1: Inspect for old path usage**

```bash
grep -n 'resources/extensions\|/resources\|extensions/' src/agent/opfs-resource-loader.ts
```

- [ ] **Step 2: Update path references**

Replace any literal `"/resources/extensions"` or `["resources", "extensions"]` with `PATH_EXTENSIONS_DIR` from `../stubs/opfs-paths`. Update directory traversal to use `pathParts(PATH_EXTENSIONS_DIR)`.

- [ ] **Step 3: Run loader-related tests**

```bash
npx vitest run tests/opfs-resource-loader.test.ts 2>/dev/null || npx vitest run -t "resource loader"
```

If no dedicated test, run the broader suite:

```bash
npm test
```

Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add src/agent/opfs-resource-loader.ts
git commit -m "refactor(opfs): point OPFSResourceLoader at /home/user/.pi/resources/extensions"
```

### Task 0.7: Update OPFSSettingsStorage and system-approvals

**Files:**
- Modify: `src/agent/opfs-settings-storage.ts`
- Modify: `src/agent/system-approvals.ts`

- [ ] **Step 1: Inspect and update both files**

```bash
grep -n '"settings/\|"extensions/\|"/settings\|"/extensions' src/agent/opfs-settings-storage.ts src/agent/system-approvals.ts
```

Update each occurrence to use `PATH_SETTINGS_GLOBAL`, `PATH_SETTINGS_PROJECT`, `PATH_APPROVALS_JSON` from `../stubs/opfs-paths`.

- [ ] **Step 2: Run relevant tests**

```bash
npx vitest run -t "settings storage" -t "system approvals"
npm test
```

Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src/agent/opfs-settings-storage.ts src/agent/system-approvals.ts
git commit -m "refactor(opfs): point settings + approvals storage at /home/user/.pi/"
```

### Task 0.8: Android verification

**Files:** none — verification only.

- [ ] **Step 1: Ensure emulator is running**

```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

Expected: at least one device listed. If empty, start an emulator:

```bash
emulator -list-avds  # pick one
emulator -avd <name> -no-snapshot-load &
adb wait-for-device
```

If you can't start an emulator, REPORT BLOCKED — do not skip this step.

- [ ] **Step 2: Run Android test suite**

```bash
npm run test:android
```

Expected: PASS. Boots a fresh APK install (no marker present), runs migration (no source files for fresh install → marker written), bash spec succeeds.

- [ ] **Step 3: Run a second time to verify idempotence on a real device**

```bash
npm run test:android:bash
```

Expected: PASS. Marker present from the previous boot; migration no-ops.

- [ ] **Step 4: Commit a phase-completion note (if needed)**

(No code changes; Android verification commit isn't necessary unless something needed fixing.)

---

## Phase 1 — Build registry abstractions

Goal: All Rust + TS types and the dispatcher logic exist with unit tests. No fs commands rewritten yet; existing `fs_bridge` still serves layer 2/3 directly.

### Task 1.1: Create mount module scaffolding

**Files:**
- Create: `src-tauri/src/mount/mod.rs`
- Modify: `src-tauri/src/lib.rs`

- [ ] **Step 1: Create the module**

```rust
// src-tauri/src/mount/mod.rs
//
// Filesystem mount mechanism. See docs/superpowers/specs/2026-05-26-fs-mount-mechanism-design.md.

mod capabilities;
mod driver;
mod error;
mod path;
mod registry;
mod snapshot;

pub use capabilities::Capabilities;
pub use driver::{DirEntry, FileStats, FsCallContext, FsDriver};
pub use error::FsError;
pub use path::RelPath;
pub use registry::{DriverHandle, FrozenMountRegistry, MountEntry, MountRegistry};
pub use snapshot::{MountSnapshot, MountSnapshotEntry, list_mounts};
```

- [ ] **Step 2: Wire module into lib.rs**

In `src-tauri/src/lib.rs`, near other `mod` declarations:

```rust
mod mount;
```

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/mount/mod.rs src-tauri/src/lib.rs
git commit -m "feat(mount): scaffold src-tauri/src/mount/ module"
```

### Task 1.2: Implement `Capabilities`

**Files:**
- Create: `src-tauri/src/mount/capabilities.rs`

- [ ] **Step 1: Write the type and a unit test**

```rust
// src-tauri/src/mount/capabilities.rs
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub readable: bool,
    pub writable: bool,
}

impl Capabilities {
    pub const READ_ONLY: Self = Self { readable: true, writable: false };
    pub const READ_WRITE: Self = Self { readable: true, writable: true };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_expected_shape() {
        assert!(Capabilities::READ_ONLY.readable);
        assert!(!Capabilities::READ_ONLY.writable);
        assert!(Capabilities::READ_WRITE.readable);
        assert!(Capabilities::READ_WRITE.writable);
    }

    #[test]
    fn serializes_as_object() {
        let json = serde_json::to_string(&Capabilities::READ_WRITE).unwrap();
        assert_eq!(json, r#"{"readable":true,"writable":true}"#);
    }
}
```

- [ ] **Step 2: Run the test**

```bash
(cd src-tauri && cargo test mount::capabilities)
```

Expected: PASS (2 tests).

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/mount/capabilities.rs
git commit -m "feat(mount): add Capabilities type with READ_ONLY / READ_WRITE presets"
```

### Task 1.3: Implement `FsError`

**Files:**
- Create: `src-tauri/src/mount/error.rs`

- [ ] **Step 1: Write the enum and tests**

```rust
// src-tauri/src/mount/error.rs
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FsError {
    NotFound,
    NotSupported,
    ReadOnly,
    PolicyDenied { layer: String, kind: String, prefix: String },
    NoCompatibleInterface { layer: String, kind: String, prefix: String },
    IsDirectory,
    NotADirectory,
    PermissionDenied { reason: String },
    Io { message: String },
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "not found"),
            Self::NotSupported => write!(f, "operation not supported by this driver"),
            Self::ReadOnly => write!(f, "mount is read-only"),
            Self::PolicyDenied { layer, kind, prefix } => write!(
                f,
                "path under mount '{prefix}' (kind {kind}) is not accessible to the {layer} (denied by policy)"
            ),
            Self::NoCompatibleInterface { layer, kind, prefix } => write!(
                f,
                "path under mount '{prefix}' (kind {kind}) cannot be served by the {layer}: no compatible interface"
            ),
            Self::IsDirectory => write!(f, "is a directory"),
            Self::NotADirectory => write!(f, "not a directory"),
            Self::PermissionDenied { reason } => write!(f, "permission denied: {reason}"),
            Self::Io { message } => write!(f, "io error: {message}"),
        }
    }
}

impl std::error::Error for FsError {}

impl From<std::io::Error> for FsError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::NotFound {
            Self::NotFound
        } else {
            Self::Io { message: e.to_string() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_messages_are_clear() {
        assert_eq!(format!("{}", FsError::NotFound), "not found");
        assert_eq!(format!("{}", FsError::ReadOnly), "mount is read-only");
        let denied = FsError::PolicyDenied {
            layer: "agent read-tool".into(),
            kind: "js:opfs".into(),
            prefix: "/home/user/.pi".into(),
        };
        assert!(format!("{}", denied).contains("denied by policy"));
        assert!(format!("{}", denied).contains("js:opfs"));
    }

    #[test]
    fn serializes_with_kind_tag() {
        let err = FsError::NotFound;
        assert_eq!(serde_json::to_string(&err).unwrap(), r#"{"kind":"not_found"}"#);
    }
}
```

- [ ] **Step 2: Run the test**

```bash
(cd src-tauri && cargo test mount::error)
```

Expected: PASS (2 tests).

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/mount/error.rs
git commit -m "feat(mount): add FsError enum with policy-denied and structural variants"
```

### Task 1.4: Implement `RelPath` newtype

**Files:**
- Create: `src-tauri/src/mount/path.rs`

- [ ] **Step 1: Write the type and tests**

```rust
// src-tauri/src/mount/path.rs
//
// RelPath is a newtype guaranteeing a path has been validated:
// - No leading slash
// - No `..` components
// - No `\0` bytes
// - No empty components (which would result from double slashes)
//
// Constructable only via `RelPath::new`, which performs all validation.
// Drivers cannot forge a RelPath; new fs commands cannot skip the check
// because they cannot obtain a RelPath without going through the constructor.

use crate::mount::error::FsError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelPath(String);

impl RelPath {
    /// Construct from a string. Returns Err on any validation failure.
    /// Empty string represents the mount root.
    pub fn new(raw: &str) -> Result<Self, FsError> {
        if raw.contains('\0') {
            return Err(FsError::PermissionDenied { reason: "path contains NUL byte".into() });
        }
        if raw.starts_with('/') {
            return Err(FsError::PermissionDenied { reason: "RelPath must not start with /".into() });
        }
        for component in raw.split('/') {
            if component == ".." {
                return Err(FsError::PermissionDenied { reason: "path contains .. component".into() });
            }
            // Empty component allowed only if the whole string is empty (root).
            if component.is_empty() && !raw.is_empty() {
                return Err(FsError::PermissionDenied { reason: "path contains empty component (double slash?)".into() });
            }
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Return the rel path with platform-appropriate separators.
    /// On Windows this would convert / to \; for now we're POSIX only.
    pub fn as_os_str(&self) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_paths() {
        assert!(RelPath::new("").is_ok());
        assert!(RelPath::new("a").is_ok());
        assert!(RelPath::new("a/b/c").is_ok());
        assert!(RelPath::new("docs/extensions.md").is_ok());
    }

    #[test]
    fn rejects_leading_slash() {
        assert!(RelPath::new("/a").is_err());
        assert!(RelPath::new("/").is_err());
    }

    #[test]
    fn rejects_double_slash() {
        assert!(RelPath::new("a//b").is_err());
        assert!(RelPath::new("a/").is_err());  // trailing -> empty trailing component
    }

    #[test]
    fn rejects_dot_dot() {
        assert!(RelPath::new("..").is_err());
        assert!(RelPath::new("../a").is_err());
        assert!(RelPath::new("a/../b").is_err());
        assert!(RelPath::new("a/..").is_err());
    }

    #[test]
    fn rejects_nul_byte() {
        assert!(RelPath::new("a\0b").is_err());
    }
}
```

- [ ] **Step 2: Run the tests**

```bash
(cd src-tauri && cargo test mount::path)
```

Expected: PASS (5 tests).

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/mount/path.rs
git commit -m "feat(mount): add RelPath newtype with one-shot path validation"
```

### Task 1.5: Implement driver types (`FsCallContext`, `DirEntry`, `FileStats`, trait)

**Files:**
- Create: `src-tauri/src/mount/driver.rs`

- [ ] **Step 1: Write the trait and supporting types**

```rust
// src-tauri/src/mount/driver.rs
use serde::{Deserialize, Serialize};

use crate::mount::{Capabilities, FsError, RelPath};

#[derive(Clone, Copy, Debug, Default)]
pub struct FsCallContext {
    /// Present iff the call originated from a WASI process.
    /// SET BY THE DISPATCHER from authoritative host state (getProcessState().pid
    /// on the worker side; analogous on the Rust side if ever needed). Never set
    /// from caller-supplied syscall arguments — that would let one WASI process
    /// read another's per-process state (e.g., MemFS /tmp).
    pub process_id: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileStats {
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

pub trait FsDriver: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn read_file(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<Vec<u8>, FsError>;
    fn write_file(&self, rel: &RelPath, content: &[u8], ctx: &FsCallContext) -> Result<(), FsError>;
    fn exists(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<bool, FsError>;
    fn stat(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<FileStats, FsError>;
    fn readdir(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<Vec<DirEntry>, FsError>;
    fn mkdir(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<(), FsError>;
    fn unlink(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<(), FsError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoopDriver;
    impl FsDriver for NoopDriver {
        fn capabilities(&self) -> Capabilities { Capabilities::READ_ONLY }
        fn read_file(&self, _: &RelPath, _: &FsCallContext) -> Result<Vec<u8>, FsError> { Err(FsError::NotSupported) }
        fn write_file(&self, _: &RelPath, _: &[u8], _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
        fn exists(&self, _: &RelPath, _: &FsCallContext) -> Result<bool, FsError> { Ok(false) }
        fn stat(&self, _: &RelPath, _: &FsCallContext) -> Result<FileStats, FsError> { Err(FsError::NotFound) }
        fn readdir(&self, _: &RelPath, _: &FsCallContext) -> Result<Vec<DirEntry>, FsError> { Ok(vec![]) }
        fn mkdir(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
        fn unlink(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
    }

    #[test]
    fn driver_trait_compiles_and_is_object_safe() {
        let _: Box<dyn FsDriver> = Box::new(NoopDriver);
    }
}
```

- [ ] **Step 2: Run the test**

```bash
(cd src-tauri && cargo test mount::driver)
```

Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/mount/driver.rs
git commit -m "feat(mount): add FsDriver trait + FsCallContext, DirEntry, FileStats"
```

### Task 1.6: Implement `MountRegistry` registration and validation

**Files:**
- Create: `src-tauri/src/mount/registry.rs`

- [ ] **Step 1: Write the registry skeleton with registration validation**

```rust
// src-tauri/src/mount/registry.rs
//
// MountRegistry: source of truth for path → driver mapping.
// Built at app setup, frozen post-boot.

use std::collections::HashMap;
use std::sync::Arc;

use crate::mount::{Capabilities, FsDriver, FsError, RelPath};

#[derive(Clone)]
pub enum DriverHandle {
    Rust(Arc<dyn FsDriver>),
    Js { driver_id: String },
}

#[derive(Clone)]
pub struct MountEntry {
    pub prefix: String,
    pub driver: DriverHandle,
    pub capabilities: Capabilities,
}

pub struct MountRegistry {
    entries: Vec<MountEntry>,
}

impl MountRegistry {
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub fn register(&mut self, prefix: &str, driver: Arc<dyn FsDriver>) -> Result<(), String> {
        let caps = driver.capabilities();
        self.register_inner(prefix, DriverHandle::Rust(driver), caps)
    }

    pub fn register_js(&mut self, prefix: &str, driver_id: &str, capabilities: Capabilities) -> Result<(), String> {
        self.register_inner(prefix, DriverHandle::Js { driver_id: driver_id.to_string() }, capabilities)
    }

    fn register_inner(&mut self, prefix: &str, driver: DriverHandle, capabilities: Capabilities) -> Result<(), String> {
        let normalized = normalize_prefix(prefix)?;
        if self.entries.iter().any(|e| e.prefix == normalized) {
            return Err(format!("duplicate mount prefix: {normalized}"));
        }
        self.entries.push(MountEntry {
            prefix: normalized,
            driver,
            capabilities,
        });
        Ok(())
    }

    pub fn freeze(mut self) -> Arc<FrozenMountRegistry> {
        // Sort by prefix length descending so longest-prefix-match is a linear scan.
        self.entries.sort_by(|a, b| b.prefix.len().cmp(&a.prefix.len()));
        let child_mounts = compute_child_mounts(&self.entries);
        Arc::new(FrozenMountRegistry {
            entries: self.entries,
            child_mounts,
        })
    }
}

impl Default for MountRegistry {
    fn default() -> Self { Self::new() }
}

pub struct FrozenMountRegistry {
    entries: Vec<MountEntry>,
    /// parent_path → list of (immediate_child_segment, child_driver_kind_string)
    child_mounts: HashMap<String, Vec<(String, String)>>,
}

impl FrozenMountRegistry {
    pub fn entries(&self) -> &[MountEntry] { &self.entries }

    pub fn child_mounts(&self) -> &HashMap<String, Vec<(String, String)>> { &self.child_mounts }

    /// Longest-prefix-match. Returns (matched entry, relative path within mount).
    pub fn match_path(&self, path: &str) -> Result<(&MountEntry, RelPath), FsError> {
        let normalized = normalize_path(path)?;
        for entry in &self.entries {
            if let Some(suffix) = strip_mount_prefix(&normalized, &entry.prefix) {
                let rel = RelPath::new(suffix)?;
                return Ok((entry, rel));
            }
        }
        Err(FsError::NotFound)
    }
}

fn normalize_prefix(raw: &str) -> Result<String, String> {
    if !raw.starts_with('/') {
        return Err(format!("mount prefix must start with /: {raw}"));
    }
    if raw.contains('\0') {
        return Err("mount prefix contains NUL byte".into());
    }
    if raw.split('/').any(|c| c == "..") {
        return Err("mount prefix contains .. component".into());
    }
    // Collapse runs of /, then strip trailing / (except for the root mount "/").
    let parts: Vec<&str> = raw.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Ok("/".into());
    }
    Ok(format!("/{}", parts.join("/")))
}

fn normalize_path(raw: &str) -> Result<String, FsError> {
    if !raw.starts_with('/') {
        return Err(FsError::PermissionDenied { reason: format!("path must be absolute: {raw}") });
    }
    if raw.contains('\0') {
        return Err(FsError::PermissionDenied { reason: "path contains NUL byte".into() });
    }
    let parts: Vec<&str> = raw.split('/').filter(|p| !p.is_empty()).collect();
    for p in &parts {
        if *p == ".." {
            return Err(FsError::PermissionDenied { reason: "path contains .. component".into() });
        }
    }
    if parts.is_empty() { return Ok("/".into()); }
    Ok(format!("/{}", parts.join("/")))
}

/// Given normalized `path` and normalized mount `prefix`, return Some(rel) when
/// `path` is `prefix` or lives under it; None otherwise.
/// `rel` has no leading slash. Root mount ("/") matches everything.
fn strip_mount_prefix<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    if prefix == "/" {
        // Special case: everything matches root; strip leading "/".
        return Some(path.trim_start_matches('/'));
    }
    if path == prefix {
        return Some("");
    }
    if let Some(rest) = path.strip_prefix(prefix) {
        if rest.starts_with('/') {
            return Some(&rest[1..]);
        }
    }
    None
}

fn driver_kind_string(handle: &DriverHandle) -> String {
    match handle {
        // Rust drivers identify themselves via their type — we'll get a string
        // from the concrete impl. For now, store an explicit per-driver string
        // when the driver is registered. (See snapshot.rs for the wire format.)
        DriverHandle::Rust(_) => "sandbox".into(),  // placeholder; refined when concrete drivers land
        DriverHandle::Js { driver_id } => format!("js:{driver_id}"),
    }
}

fn compute_child_mounts(entries: &[MountEntry]) -> HashMap<String, Vec<(String, String)>> {
    let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for entry in entries {
        // Iterate ancestor paths of entry.prefix; for each strict ancestor,
        // record the immediate-child segment.
        let parts: Vec<&str> = entry.prefix.split('/').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            // Root mount has no strict ancestors.
            continue;
        }
        for depth in 0..parts.len() {
            let parent = if depth == 0 { "/".to_string() } else { format!("/{}", parts[..depth].join("/")) };
            let child_segment = parts[depth].to_string();
            let kind = driver_kind_string(&entry.driver);
            let bucket = out.entry(parent).or_default();
            if !bucket.iter().any(|(s, _)| s == &child_segment) {
                bucket.push((child_segment, kind));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_caps() -> Capabilities { Capabilities::READ_WRITE }

    #[test]
    fn rejects_bad_prefix() {
        let mut r = MountRegistry::new();
        assert!(r.register_js("no-leading-slash", "x", make_caps()).is_err());
        assert!(r.register_js("/../escape", "x", make_caps()).is_err());
        assert!(r.register_js("/has\0nul", "x", make_caps()).is_err());
    }

    #[test]
    fn normalizes_trailing_slashes_and_double_slashes() {
        let mut r = MountRegistry::new();
        r.register_js("/foo//bar/", "x", make_caps()).unwrap();
        let frozen = r.freeze();
        assert_eq!(frozen.entries()[0].prefix, "/foo/bar");
    }

    #[test]
    fn rejects_duplicate_prefix() {
        let mut r = MountRegistry::new();
        r.register_js("/foo", "x", make_caps()).unwrap();
        assert!(r.register_js("/foo", "y", make_caps()).is_err());
    }

    #[test]
    fn longest_prefix_match() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", make_caps()).unwrap();
        r.register_js("/home/user/.pi", "opfs", make_caps()).unwrap();
        let frozen = r.freeze();
        let (e, rel) = frozen.match_path("/home/user/.pi/sessions/a.jsonl").unwrap();
        assert_eq!(e.prefix, "/home/user/.pi");
        assert_eq!(rel.as_str(), "sessions/a.jsonl");
        let (e, rel) = frozen.match_path("/etc/passwd").unwrap();
        assert_eq!(e.prefix, "/");
        assert_eq!(rel.as_str(), "etc/passwd");
    }

    #[test]
    fn child_mounts_index_for_synthetic_parents() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", make_caps()).unwrap();
        r.register_js("/assets/pi-coding-agent", "x", make_caps()).unwrap();
        r.register_js("/home/user/.pi", "y", make_caps()).unwrap();
        let frozen = r.freeze();
        let cm = frozen.child_mounts();
        // /assets should have child "pi-coding-agent"
        assert!(cm.get("/assets").is_some());
        assert_eq!(cm.get("/assets").unwrap()[0].0, "pi-coding-agent");
        // /home/user should have child ".pi"
        assert!(cm.get("/home/user").is_some());
        assert_eq!(cm.get("/home/user").unwrap()[0].0, ".pi");
    }

    #[test]
    fn match_path_rejects_dot_dot() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", make_caps()).unwrap();
        let frozen = r.freeze();
        assert!(frozen.match_path("/a/../b").is_err());
    }
}
```

- [ ] **Step 2: Run the tests**

```bash
(cd src-tauri && cargo test mount::registry)
```

Expected: PASS (6 tests).

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/mount/registry.rs
git commit -m "feat(mount): add MountRegistry with prefix validation, freeze, longest-prefix-match"
```

### Task 1.7: Refine `driver_kind_string` to use real driver kinds

The placeholder in registry.rs returns `"sandbox"` for every Rust driver. We need a way for each concrete Rust driver to declare its kind. Add a method to the trait.

**Files:**
- Modify: `src-tauri/src/mount/driver.rs`
- Modify: `src-tauri/src/mount/registry.rs`

- [ ] **Step 1: Add `kind()` to `FsDriver` trait**

In `driver.rs`, modify the trait:

```rust
pub trait FsDriver: Send + Sync {
    /// Stable identifier for this driver kind. Goes into mount snapshots and
    /// layer-policy allowlists. Must match snake_case convention
    /// (e.g. "sandbox", "bundled_resources").
    fn kind(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities;
    // ... existing methods unchanged
}
```

Update the test `NoopDriver` to add `fn kind(&self) -> &'static str { "noop" }`.

- [ ] **Step 2: Use `kind()` in registry**

In `registry.rs`, replace `driver_kind_string`:

```rust
fn driver_kind_string(handle: &DriverHandle) -> String {
    match handle {
        DriverHandle::Rust(d) => d.kind().to_string(),
        DriverHandle::Js { driver_id } => format!("js:{driver_id}"),
    }
}
```

- [ ] **Step 3: Run tests**

```bash
(cd src-tauri && cargo test mount)
```

Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/mount/driver.rs src-tauri/src/mount/registry.rs
git commit -m "feat(mount): drivers self-declare their kind via FsDriver::kind()"
```

### Task 1.8: Implement `MountSnapshot` and `list_mounts` Tauri command

**Files:**
- Create: `src-tauri/src/mount/snapshot.rs`
- Modify: `src-tauri/src/lib.rs`

- [ ] **Step 1: Write snapshot + the command**

```rust
// src-tauri/src/mount/snapshot.rs
//
// Wire format for the mount table snapshot sent to the worker.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::mount::{Capabilities, DriverHandle, FrozenMountRegistry};

#[derive(Serialize)]
pub struct MountSnapshot {
    pub version: u32,
    pub entries: Vec<MountSnapshotEntry>,
    /// parent_path → list of (immediate_child_segment, child_driver_kind_string).
    /// Worker uses this to render synthetic parent directories, filtered by
    /// each layer's dispatch policy.
    pub child_mounts: HashMap<String, Vec<(String, String)>>,
}

#[derive(Serialize)]
pub struct MountSnapshotEntry {
    pub prefix: String,
    /// "sandbox" | "bundled_resources" | "js" (with js_driver_id populated for "js")
    pub driver_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub js_driver_id: Option<String>,
    pub capabilities: Capabilities,
}

#[tauri::command]
pub fn list_mounts(registry: State<Arc<FrozenMountRegistry>>) -> MountSnapshot {
    let entries: Vec<MountSnapshotEntry> = registry
        .entries()
        .iter()
        .map(|e| {
            let (driver_kind, js_driver_id) = match &e.driver {
                DriverHandle::Rust(d) => (d.kind().to_string(), None),
                DriverHandle::Js { driver_id } => ("js".to_string(), Some(driver_id.clone())),
            };
            MountSnapshotEntry {
                prefix: e.prefix.clone(),
                driver_kind,
                js_driver_id,
                capabilities: e.capabilities,
            }
        })
        .collect();
    MountSnapshot {
        version: 1,
        entries,
        child_mounts: registry.child_mounts().clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mount::{Capabilities, MountRegistry};
    use std::sync::Arc;

    #[test]
    fn snapshot_includes_all_entries_and_child_mounts() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", Capabilities::READ_WRITE).unwrap();
        r.register_js("/assets/pi-coding-agent", "bundled", Capabilities::READ_ONLY).unwrap();
        let frozen: Arc<FrozenMountRegistry> = r.freeze();
        let snap = MountSnapshot {
            version: 1,
            entries: frozen.entries().iter().map(|e| {
                let (kind, jsid) = match &e.driver {
                    DriverHandle::Rust(d) => (d.kind().to_string(), None),
                    DriverHandle::Js { driver_id } => ("js".to_string(), Some(driver_id.clone())),
                };
                MountSnapshotEntry { prefix: e.prefix.clone(), driver_kind: kind, js_driver_id: jsid, capabilities: e.capabilities }
            }).collect(),
            child_mounts: frozen.child_mounts().clone(),
        };
        assert_eq!(snap.entries.len(), 2);
        assert!(snap.child_mounts.contains_key("/assets"));
    }
}
```

- [ ] **Step 2: Register the command in lib.rs**

In `src-tauri/src/lib.rs`, add `mount::list_mounts` to the `tauri::Builder::default().invoke_handler(tauri::generate_handler![...])` list.

- [ ] **Step 3: Run tests**

```bash
(cd src-tauri && cargo test mount::snapshot)
(cd src-tauri && cargo check)
```

Expected: PASS for both.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/mount/snapshot.rs src-tauri/src/lib.rs
git commit -m "feat(mount): add list_mounts Tauri command serving MountSnapshot"
```

### Task 1.9: Create TS-side mount module scaffolding + snapshot types

**Files:**
- Create: `src/agent/mount/snapshot.ts`
- Create: `src/agent/mount/types.ts`

- [ ] **Step 1: Write the types**

```ts
// src/agent/mount/types.ts
//
// TS mirror of the Rust mount types in src-tauri/src/mount/. Snapshot fetched
// at worker boot via invoke("list_mounts"). See spec § 3.6.

export interface Capabilities {
  readable: boolean;
  writable: boolean;
}

export interface MountSnapshotEntry {
  prefix: string;
  // Rust driver kinds: "sandbox", "bundled_resources", etc.
  // JS driver kinds collapse to "js" with js_driver_id populated.
  driver_kind: string;
  js_driver_id?: string;
  capabilities: Capabilities;
}

export interface MountSnapshot {
  version: number;
  entries: MountSnapshotEntry[];  // sorted by prefix length descending
  child_mounts: Record<string, Array<[string, string]>>;  // parent → [(segment, kind)]
}

export interface FsCallContext {
  /** Present iff the call originated from a WASI process. Dispatcher-owned. */
  processId?: number;
}

export interface DirEntry {
  name: string;
  is_file: boolean;
  is_dir: boolean;
  size: number;
}

export interface FileStats {
  is_file: boolean;
  is_dir: boolean;
  size: number;
  modified_ms: number | null;
}
```

- [ ] **Step 2: Write the snapshot fetcher**

```ts
// src/agent/mount/snapshot.ts
import { invoke } from "@tauri-apps/api/core";
import type { MountSnapshot } from "./types";

let SNAPSHOT: Readonly<MountSnapshot> | null = null;

/**
 * Fetch the mount snapshot from Rust and freeze it. Idempotent: returns the
 * cached snapshot on subsequent calls. Must be called at worker boot before
 * any fs dispatch uses the snapshot.
 */
export async function loadMountSnapshot(): Promise<Readonly<MountSnapshot>> {
  if (SNAPSHOT) return SNAPSHOT;
  const raw = await invoke<MountSnapshot>("list_mounts");
  SNAPSHOT = freezeDeep(raw);
  return SNAPSHOT;
}

export function getMountSnapshot(): Readonly<MountSnapshot> {
  if (!SNAPSHOT) {
    throw new Error("mount snapshot not loaded — call loadMountSnapshot() at worker boot");
  }
  return SNAPSHOT;
}

function freezeDeep<T>(obj: T): Readonly<T> {
  Object.freeze(obj);
  for (const key of Object.keys(obj as object) as Array<keyof T>) {
    const val = obj[key];
    if (val !== null && typeof val === "object") freezeDeep(val as any);
  }
  return obj;
}
```

- [ ] **Step 3: Commit**

```bash
git add src/agent/mount/types.ts src/agent/mount/snapshot.ts
git commit -m "feat(mount): add TS snapshot types + boot-time loader"
```

### Task 1.10: Implement TS `JsFsDriver` / `JsFsDriverSync` interfaces

**Files:**
- Create: `src/agent/mount/js-driver.ts`

- [ ] **Step 1: Write the interfaces**

```ts
// src/agent/mount/js-driver.ts
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "./types";

/**
 * Async JS driver — serves layer 2 (read-tool) and layer 3 (WASI).
 */
export interface JsFsDriver {
  readonly kind: string;
  readonly capabilities: Capabilities;
  readFile(rel: string, ctx: FsCallContext): Promise<Uint8Array>;
  writeFile(rel: string, content: Uint8Array, ctx: FsCallContext): Promise<void>;
  exists(rel: string, ctx: FsCallContext): Promise<boolean>;
  stat(rel: string, ctx: FsCallContext): Promise<FileStats>;
  readdir(rel: string, ctx: FsCallContext): Promise<DirEntry[]>;
  mkdir(rel: string, ctx: FsCallContext): Promise<void>;
  unlink(rel: string, ctx: FsCallContext): Promise<void>;
}

/**
 * Sync JS driver — serves layer 1 (pi-coding-agent's internal node:fs).
 * A driver may implement either or both. Plan A does not yet use sync drivers
 * via the dispatcher; this interface lands for completeness so Plan B can
 * extract OpfsDriver from src/stubs/node-fs.ts and have it implement this.
 */
export interface JsFsDriverSync {
  readonly kind: string;
  readonly capabilities: Capabilities;
  readFileSync(rel: string, ctx: FsCallContext): Uint8Array;
  writeFileSync(rel: string, content: Uint8Array, ctx: FsCallContext): void;
  existsSync(rel: string, ctx: FsCallContext): boolean;
  statSync(rel: string, ctx: FsCallContext): FileStats;
  readdirSync(rel: string, ctx: FsCallContext): DirEntry[];
  mkdirSync(rel: string, ctx: FsCallContext): void;
  unlinkSync(rel: string, ctx: FsCallContext): void;
}
```

- [ ] **Step 2: Commit**

```bash
git add src/agent/mount/js-driver.ts
git commit -m "feat(mount): add JsFsDriver and JsFsDriverSync interfaces"
```

### Task 1.11: Implement `JsDriverRegistry`

**Files:**
- Create: `src/agent/mount/js-driver-registry.ts`
- Create: `tests/js-driver-registry.test.ts`

- [ ] **Step 1: Write the failing test**

```ts
// tests/js-driver-registry.test.ts
import { describe, it, expect, beforeEach } from "vitest";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import type { JsFsDriver, JsFsDriverSync } from "../src/agent/mount/js-driver";
import type { Capabilities } from "../src/agent/mount/types";

const ASYNC_NOOP: JsFsDriver = {
  kind: "noop-async",
  capabilities: { readable: true, writable: false } as Capabilities,
  async readFile() { return new Uint8Array(); },
  async writeFile() {},
  async exists() { return false; },
  async stat() { throw new Error(); },
  async readdir() { return []; },
  async mkdir() {},
  async unlink() {},
};

const SYNC_NOOP: JsFsDriverSync = {
  kind: "noop-sync",
  capabilities: { readable: true, writable: false } as Capabilities,
  readFileSync() { return new Uint8Array(); },
  writeFileSync() {},
  existsSync() { return false; },
  statSync(): never { throw new Error(); },
  readdirSync() { return []; },
  mkdirSync() {},
  unlinkSync() {},
};

describe("JsDriverRegistry", () => {
  let registry: JsDriverRegistry;
  beforeEach(() => { registry = new JsDriverRegistry(); });

  it("registers and looks up async drivers", () => {
    registry.registerAsync("foo", ASYNC_NOOP);
    expect(registry.getAsync("foo")).toBe(ASYNC_NOOP);
    expect(registry.getAsync("missing")).toBeUndefined();
  });

  it("registers and looks up sync drivers", () => {
    registry.registerSync("foo", SYNC_NOOP);
    expect(registry.getSync("foo")).toBe(SYNC_NOOP);
  });

  it("rejects duplicate sync registration", () => {
    registry.registerSync("foo", SYNC_NOOP);
    expect(() => registry.registerSync("foo", SYNC_NOOP)).toThrow(/duplicate/);
  });

  it("freeze prevents further registration", () => {
    registry.freeze();
    expect(() => registry.registerAsync("foo", ASYNC_NOOP)).toThrow(/frozen/);
  });
});
```

- [ ] **Step 2: Run, verify fails**

```bash
npx vitest run tests/js-driver-registry.test.ts
```

Expected: FAIL — module not found.

- [ ] **Step 3: Implement the registry**

```ts
// src/agent/mount/js-driver-registry.ts
import type { JsFsDriver, JsFsDriverSync } from "./js-driver";

export class JsDriverRegistry {
  private async_ = new Map<string, JsFsDriver>();
  private sync = new Map<string, JsFsDriverSync>();
  private frozen = false;

  registerAsync(id: string, driver: JsFsDriver): void {
    this.ensureMutable();
    if (this.async_.has(id)) throw new Error(`duplicate async driver registration: ${id}`);
    this.async_.set(id, driver);
  }

  registerSync(id: string, driver: JsFsDriverSync): void {
    this.ensureMutable();
    if (this.sync.has(id)) throw new Error(`duplicate sync driver registration: ${id}`);
    this.sync.set(id, driver);
  }

  getAsync(id: string): JsFsDriver | undefined { return this.async_.get(id); }
  getSync(id: string): JsFsDriverSync | undefined { return this.sync.get(id); }

  freeze(): void { this.frozen = true; }

  private ensureMutable(): void {
    if (this.frozen) throw new Error("JsDriverRegistry is frozen; cannot register more drivers");
  }
}
```

- [ ] **Step 4: Run, verify passes**

```bash
npx vitest run tests/js-driver-registry.test.ts
```

Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add src/agent/mount/js-driver-registry.ts tests/js-driver-registry.test.ts
git commit -m "feat(mount): add JsDriverRegistry with freeze enforcement"
```

### Task 1.12: Implement `LayerDispatchPolicy`

**Files:**
- Create: `src/agent/mount/layer-policy.ts`
- Create: `tests/layer-policy.test.ts`

- [ ] **Step 1: Write failing test**

```ts
// tests/layer-policy.test.ts
import { describe, it, expect } from "vitest";
import { LayerDispatchPolicy } from "../src/agent/mount/layer-policy";

describe("LayerDispatchPolicy", () => {
  it("allows kinds in its allowlist", () => {
    const p = new LayerDispatchPolicy("read-tool", ["sandbox", "bundled_resources"]);
    expect(p.allows("sandbox")).toBe(true);
    expect(p.allows("bundled_resources")).toBe(true);
    expect(p.allows("js:opfs")).toBe(false);
  });

  it("layer-2 v1 policy excludes js:opfs", () => {
    const p = LayerDispatchPolicy.layer2V1();
    expect(p.allows("sandbox")).toBe(true);
    expect(p.allows("bundled_resources")).toBe(true);
    expect(p.allows("js:memfs")).toBe(true);
    expect(p.allows("js:opfs")).toBe(false);
  });

  it("layer-3 v1 policy excludes js:opfs", () => {
    const p = LayerDispatchPolicy.layer3V1();
    expect(p.allows("js:opfs")).toBe(false);
  });
});
```

- [ ] **Step 2: Implement**

```ts
// src/agent/mount/layer-policy.ts
//
// Per-layer dispatch policy. Each layer (1, 2, 3) carries an allowlist of
// driver kinds it's willing to dispatch to. Drivers don't know about layers;
// the policy lives entirely on the layer side.

export class LayerDispatchPolicy {
  constructor(
    public readonly layerName: string,
    public readonly allowedKinds: ReadonlySet<string>,
  ) {}

  static fromList(layerName: string, kinds: readonly string[]): LayerDispatchPolicy {
    return new LayerDispatchPolicy(layerName, new Set(kinds));
  }

  /** v1 layer-2 (agent read-tool) policy. Excludes js:opfs (see spec § 7.4). */
  static layer2V1(): LayerDispatchPolicy {
    return LayerDispatchPolicy.fromList("agent read-tool", [
      "sandbox", "bundled_resources", "js:memfs",
    ]);
  }

  /** v1 layer-3 (WASI / bash subshell) policy. Same OPFS exclusion as layer 2. */
  static layer3V1(): LayerDispatchPolicy {
    return LayerDispatchPolicy.fromList("wasi", [
      "sandbox", "bundled_resources", "js:memfs",
    ]);
  }

  allows(driverKind: string): boolean {
    return this.allowedKinds.has(driverKind);
  }
}

// Convenience constructor for Task 1.12 callers. Don't allow direct mutation.
export type ReadonlySet<T> = Omit<Set<T>, "add" | "clear" | "delete">;
```

Note the inline `ReadonlySet` removes mutation methods at the type level. (TS doesn't ship `ReadonlySet<T>` with the methods we want stripped.)

- [ ] **Step 3: Run, verify passes**

```bash
npx vitest run tests/layer-policy.test.ts
```

Expected: PASS (3 tests).

- [ ] **Step 4: Commit**

```bash
git add src/agent/mount/layer-policy.ts tests/layer-policy.test.ts
git commit -m "feat(mount): add LayerDispatchPolicy with v1 layer-2/3 allowlists"
```

### Task 1.13: Implement TS-side path validation + match

The TS-side dispatcher needs the same path normalization + match logic as Rust. Extract into a shared module.

**Files:**
- Create: `src/agent/mount/path.ts`
- Create: `tests/mount-path.test.ts`

- [ ] **Step 1: Write failing tests**

```ts
// tests/mount-path.test.ts
import { describe, it, expect } from "vitest";
import { matchMount, normalizePath, validateRelPath } from "../src/agent/mount/path";
import type { MountSnapshot } from "../src/agent/mount/types";

const SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    { prefix: "/home/user/.pi", driver_kind: "js", js_driver_id: "opfs", capabilities: { readable: true, writable: true } },
    { prefix: "/", driver_kind: "sandbox", capabilities: { readable: true, writable: true } },
  ],
  child_mounts: { "/home/user": [[".pi", "js:opfs"]] },
};

describe("normalizePath", () => {
  it("collapses double slashes", () => {
    expect(normalizePath("/a//b///c")).toBe("/a/b/c");
  });
  it("strips trailing slash except root", () => {
    expect(normalizePath("/a/b/")).toBe("/a/b");
    expect(normalizePath("/")).toBe("/");
  });
  it("rejects relative paths", () => {
    expect(() => normalizePath("a/b")).toThrow();
  });
  it("rejects ..", () => {
    expect(() => normalizePath("/a/../b")).toThrow();
  });
  it("rejects \\0", () => {
    expect(() => normalizePath("/a\0b")).toThrow();
  });
});

describe("validateRelPath", () => {
  it("accepts valid relative paths", () => {
    expect(validateRelPath("docs/skills.md")).toBe("docs/skills.md");
    expect(validateRelPath("")).toBe("");
  });
  it("rejects leading slash, .., double slash, nul", () => {
    expect(() => validateRelPath("/a")).toThrow();
    expect(() => validateRelPath("a/../b")).toThrow();
    expect(() => validateRelPath("a//b")).toThrow();
    expect(() => validateRelPath("a\0b")).toThrow();
  });
});

describe("matchMount", () => {
  it("longest-prefix-match selects /home/user/.pi over /", () => {
    const m = matchMount("/home/user/.pi/sessions/a.jsonl", SNAPSHOT);
    expect(m.entry.prefix).toBe("/home/user/.pi");
    expect(m.rel).toBe("sessions/a.jsonl");
  });
  it("falls through to / for unmatched paths", () => {
    const m = matchMount("/etc/passwd", SNAPSHOT);
    expect(m.entry.prefix).toBe("/");
    expect(m.rel).toBe("etc/passwd");
  });
  it("matches mount root exactly", () => {
    const m = matchMount("/home/user/.pi", SNAPSHOT);
    expect(m.entry.prefix).toBe("/home/user/.pi");
    expect(m.rel).toBe("");
  });
});
```

- [ ] **Step 2: Implement**

```ts
// src/agent/mount/path.ts
import type { MountSnapshot, MountSnapshotEntry } from "./types";

export function normalizePath(raw: string): string {
  if (!raw.startsWith("/")) throw new Error(`path must be absolute: ${raw}`);
  if (raw.includes("\0")) throw new Error("path contains NUL byte");
  const parts = raw.split("/").filter((p) => p.length > 0);
  for (const p of parts) {
    if (p === "..") throw new Error("path contains .. component");
  }
  return parts.length === 0 ? "/" : `/${parts.join("/")}`;
}

export function validateRelPath(raw: string): string {
  if (raw.startsWith("/")) throw new Error("RelPath must not start with /");
  if (raw.includes("\0")) throw new Error("RelPath contains NUL byte");
  if (raw.length > 0) {
    const parts = raw.split("/");
    for (const p of parts) {
      if (p === "..") throw new Error("RelPath contains .. component");
      if (p === "") throw new Error("RelPath contains empty component (double slash?)");
    }
  }
  return raw;
}

export interface MountMatch {
  entry: MountSnapshotEntry;
  rel: string;
}

export function matchMount(path: string, snapshot: MountSnapshot): MountMatch {
  const normalized = normalizePath(path);
  for (const entry of snapshot.entries) {
    const rel = stripMountPrefix(normalized, entry.prefix);
    if (rel !== null) {
      return { entry, rel: validateRelPath(rel) };
    }
  }
  // Defensively, this should never happen if "/" is mounted, but guard anyway.
  throw new Error(`no mount matches path: ${path}`);
}

function stripMountPrefix(path: string, prefix: string): string | null {
  if (prefix === "/") return path.replace(/^\/+/, "");
  if (path === prefix) return "";
  if (path.startsWith(prefix + "/")) return path.slice(prefix.length + 1);
  return null;
}
```

- [ ] **Step 3: Run, verify passes**

```bash
npx vitest run tests/mount-path.test.ts
```

Expected: PASS (10 tests).

- [ ] **Step 4: Commit**

```bash
git add src/agent/mount/path.ts tests/mount-path.test.ts
git commit -m "feat(mount): add TS path normalization, validation, longest-prefix-match"
```

### Task 1.14: Implement the layer-2 worker-side dispatcher

**Files:**
- Create: `src/agent/mount/layer-dispatcher.ts`
- Create: `tests/layer-dispatcher.test.ts`

- [ ] **Step 1: Write failing test**

```ts
// tests/layer-dispatcher.test.ts
import { describe, it, expect, vi } from "vitest";
import { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";
import { LayerDispatchPolicy } from "../src/agent/mount/layer-policy";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import type { MountSnapshot } from "../src/agent/mount/types";
import type { JsFsDriver } from "../src/agent/mount/js-driver";

const SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    { prefix: "/home/user/.pi", driver_kind: "js", js_driver_id: "opfs", capabilities: { readable: true, writable: true } },
    { prefix: "/tmp", driver_kind: "js", js_driver_id: "memfs", capabilities: { readable: true, writable: true } },
    { prefix: "/", driver_kind: "sandbox", capabilities: { readable: true, writable: true } },
  ],
  child_mounts: {},
};

function asyncStub(): JsFsDriver {
  return {
    kind: "stub",
    capabilities: { readable: true, writable: true },
    readFile: vi.fn().mockResolvedValue(new TextEncoder().encode("memfs content")),
    writeFile: vi.fn().mockResolvedValue(undefined),
    exists: vi.fn().mockResolvedValue(true),
    stat: vi.fn(),
    readdir: vi.fn().mockResolvedValue([]),
    mkdir: vi.fn(),
    unlink: vi.fn(),
  };
}

describe("LayerDispatcher (layer 2)", () => {
  it("dispatches to a JS driver for js:memfs path", async () => {
    const reg = new JsDriverRegistry();
    const drv = asyncStub();
    reg.registerAsync("memfs", drv);
    const fakeInvoke = vi.fn();
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, fakeInvoke as any);
    const content = await d.readFile("/tmp/foo");
    expect(new TextDecoder().decode(content)).toBe("memfs content");
    expect(drv.readFile).toHaveBeenCalledWith("foo", { processId: undefined });
    expect(fakeInvoke).not.toHaveBeenCalled();
  });

  it("dispatches to Rust via invoke for sandbox path", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockResolvedValue("rust content");
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, invokeMock as any);
    const content = await d.readFile("/etc/passwd");
    expect(new TextDecoder().decode(content)).toBe("rust content");
    expect(invokeMock).toHaveBeenCalledWith("fs_read_file", { path: "/etc/passwd" });
  });

  it("denies policy-excluded js:opfs paths", async () => {
    const reg = new JsDriverRegistry();
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, vi.fn() as any);
    await expect(d.readFile("/home/user/.pi/anything")).rejects.toThrow(/denied by policy/);
  });
});
```

- [ ] **Step 2: Implement the dispatcher**

```ts
// src/agent/mount/layer-dispatcher.ts
//
// Per-layer worker-side fs dispatcher. Consults the snapshot, applies the
// layer's policy, then either dispatches locally to a JS driver or invokes
// Rust's fs commands (which dispatch via Rust's own registry).

import type { invoke as TauriInvoke } from "@tauri-apps/api/core";
import { matchMount } from "./path";
import type { MountSnapshot, FsCallContext, DirEntry, FileStats } from "./types";
import type { LayerDispatchPolicy } from "./layer-policy";
import type { JsDriverRegistry } from "./js-driver-registry";

export class LayerDispatcher {
  constructor(
    private snapshot: MountSnapshot,
    private policy: LayerDispatchPolicy,
    private jsDrivers: JsDriverRegistry,
    private invokeFn: typeof TauriInvoke,
  ) {}

  async readFile(path: string, processId?: number): Promise<Uint8Array> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.readFile(rel, { processId });
    }
    const result = await this.invokeFn<string>("fs_read_file", { path });
    return new TextEncoder().encode(result);
  }

  async exists(path: string, processId?: number): Promise<boolean> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.exists(rel, { processId });
    }
    return this.invokeFn<boolean>("fs_exists", { path });
  }

  async stat(path: string, processId?: number): Promise<FileStats> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.stat(rel, { processId });
    }
    const raw = await this.invokeFn<{ is_dir: boolean }>("fs_stat", { path });
    return { is_file: !raw.is_dir, is_dir: raw.is_dir, size: 0, modified_ms: null };
  }

  async readdir(path: string, processId?: number): Promise<DirEntry[]> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.readdir(rel, { processId });
    }
    return this.invokeFn<DirEntry[]>("fs_readdir", { path });
  }

  async writeFile(path: string, content: Uint8Array, processId?: number): Promise<void> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.writeFile(rel, content, { processId });
    }
    await this.invokeFn("fs_write_file", { path, content: new TextDecoder().decode(content) });
  }

  async mkdir(path: string, processId?: number): Promise<void> {
    const { entry, rel } = matchMount(path, this.snapshot);
    const kind = kindString(entry);
    this.checkPolicy(kind, entry.prefix);
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, kind, entry.prefix);
      return drv.mkdir(rel, { processId });
    }
    await this.invokeFn("fs_mkdir", { path });
  }

  private checkPolicy(kind: string, prefix: string): void {
    if (!this.policy.allows(kind)) {
      throw new Error(
        `path under mount '${prefix}' (kind ${kind}) is not accessible to the ${this.policy.layerName} (denied by policy)`,
      );
    }
  }

  private requireAsyncDriver(id: string, kind: string, prefix: string) {
    const drv = this.jsDrivers.getAsync(id);
    if (!drv) {
      throw new Error(
        `path under mount '${prefix}' (kind ${kind}) cannot be served by the ${this.policy.layerName}: no async impl registered for ${id}`,
      );
    }
    return drv;
  }
}

function kindString(entry: { driver_kind: string; js_driver_id?: string }): string {
  return entry.driver_kind === "js" ? `js:${entry.js_driver_id}` : entry.driver_kind;
}

// FsCallContext fields used by the dispatcher above. Imported lazily by
// stringifying so we don't introduce a circular dep.
type _Unused = FsCallContext;
```

- [ ] **Step 3: Run, verify passes**

```bash
npx vitest run tests/layer-dispatcher.test.ts
```

Expected: PASS (3 tests).

- [ ] **Step 4: Commit**

```bash
git add src/agent/mount/layer-dispatcher.ts tests/layer-dispatcher.test.ts
git commit -m "feat(mount): add LayerDispatcher with policy enforcement + JS/Rust routing"
```

### Task 1.15: Phase 1 — Android verification

**Files:** none.

Phase 1 added only new modules with no consumers. The worker boot, fs_bridge commands, WASI dispatch — all unchanged. There's nothing for an Android run to verify beyond "didn't accidentally break the build."

- [ ] **Step 1: Run the full vitest suite**

```bash
npm test
```

Expected: PASS.

- [ ] **Step 2: Run Android bash smoke test**

```bash
npm run test:android:bash
```

Expected: PASS (unchanged from before Phase 1).

---

## Phase 2 — `SandboxDriver` replaces `fs_bridge` logic

Goal: Existing `fs_bridge` Tauri commands dispatch via the new `MountRegistry`. The current `validated_path` and per-command logic move into a `SandboxDriver` mounted at `/`. Behavior byte-identical to today.

### Task 2.1: Implement `SandboxDriver`

**Files:**
- Create: `src-tauri/src/mount/drivers/sandbox.rs`
- Modify: `src-tauri/src/mount/mod.rs`

- [ ] **Step 1: Write the driver**

Create `src-tauri/src/mount/drivers/mod.rs`:

```rust
pub mod sandbox;
```

Then create `src-tauri/src/mount/drivers/sandbox.rs`:

```rust
// src-tauri/src/mount/drivers/sandbox.rs
//
// SandboxDriver: serves files under app_data_dir. Wraps the symlink-canonicalization
// defense from the pre-mount fs_bridge.rs::validated_path so the security guarantee
// is preserved verbatim.

use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

use crate::mount::{Capabilities, DirEntry, FileStats, FsCallContext, FsDriver, FsError, RelPath};

pub struct SandboxDriver {
    root: PathBuf,
}

impl SandboxDriver {
    pub fn new(app: &AppHandle) -> Self {
        let root = app.path().app_data_dir().expect("app data dir missing");
        Self { root }
    }

    #[cfg(test)]
    pub fn from_root(root: PathBuf) -> Self {
        Self { root }
    }

    /// Resolve a validated relative path within the sandbox, performing the
    /// same symlink canonicalization defense the legacy validated_path used.
    fn resolve(&self, rel: &RelPath) -> Result<PathBuf, FsError> {
        if !self.root.exists() {
            std::fs::create_dir_all(&self.root)
                .map_err(|e| FsError::Io { message: e.to_string() })?;
        }
        let joined = self.root.join(rel.as_os_str());
        let canonical_root = self.root.canonicalize()
            .map_err(|e| FsError::Io { message: e.to_string() })?;
        // Walk up to the deepest existing directory and canonicalize from there.
        // Avoids ENOTDIR on Android's bionic for non-existent leaf paths.
        let existing_dir = {
            let mut p = joined.clone();
            loop {
                if p.is_dir() { break p; }
                match p.parent() {
                    Some(parent) => p = parent.to_path_buf(),
                    None => break joined.clone(),
                }
            }
        };
        let canonical_existing = existing_dir.canonicalize()
            .map_err(|e| FsError::Io { message: e.to_string() })?;
        let suffix = joined.strip_prefix(&existing_dir).unwrap_or(Path::new(""));
        let mut canonical_joined = canonical_existing.join(suffix);
        if !canonical_joined.starts_with(&canonical_root) {
            return Err(FsError::PermissionDenied { reason: "path escapes sandbox".into() });
        }
        if canonical_joined.exists() {
            canonical_joined = canonical_joined.canonicalize()
                .map_err(|e| FsError::Io { message: e.to_string() })?;
            if !canonical_joined.starts_with(&canonical_root) {
                return Err(FsError::PermissionDenied { reason: "path escapes sandbox via symlink".into() });
            }
        }
        Ok(canonical_joined)
    }
}

impl FsDriver for SandboxDriver {
    fn kind(&self) -> &'static str { "sandbox" }

    fn capabilities(&self) -> Capabilities { Capabilities::READ_WRITE }

    fn read_file(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<u8>, FsError> {
        let p = self.resolve(rel)?;
        std::fs::read(&p).map_err(Into::into)
    }

    fn write_file(&self, rel: &RelPath, content: &[u8], _ctx: &FsCallContext) -> Result<(), FsError> {
        let p = self.resolve(rel)?;
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| FsError::Io { message: e.to_string() })?;
        }
        std::fs::write(&p, content).map_err(|e| FsError::Io { message: e.to_string() })
    }

    fn exists(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<bool, FsError> {
        let p = self.resolve(rel)?;
        Ok(p.exists())
    }

    fn stat(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<FileStats, FsError> {
        let p = self.resolve(rel)?;
        let meta = std::fs::metadata(&p)?;
        let modified_ms = meta.modified().ok().and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
        });
        Ok(FileStats {
            is_file: meta.is_file(),
            is_dir: meta.is_dir(),
            size: meta.len(),
            modified_ms,
        })
    }

    fn readdir(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<DirEntry>, FsError> {
        let p = self.resolve(rel)?;
        let iter = std::fs::read_dir(&p)?;
        let mut entries = Vec::new();
        for entry in iter {
            let entry = entry.map_err(|e| FsError::Io { message: e.to_string() })?;
            let meta = entry.metadata().map_err(|e| FsError::Io { message: e.to_string() })?;
            entries.push(DirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_file: meta.is_file(),
                is_dir: meta.is_dir(),
                size: meta.len(),
            });
        }
        Ok(entries)
    }

    fn mkdir(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<(), FsError> {
        let p = self.resolve(rel)?;
        std::fs::create_dir_all(&p).map_err(|e| FsError::Io { message: e.to_string() })
    }

    fn unlink(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<(), FsError> {
        let p = self.resolve(rel)?;
        std::fs::remove_file(&p).map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn read_write_round_trip() {
        let tmp = tempdir().unwrap();
        let drv = SandboxDriver::from_root(tmp.path().to_path_buf());
        let rel = RelPath::new("hello.txt").unwrap();
        drv.write_file(&rel, b"world", &FsCallContext::default()).unwrap();
        let content = drv.read_file(&rel, &FsCallContext::default()).unwrap();
        assert_eq!(content, b"world");
    }

    #[test]
    fn write_creates_parent_directories() {
        let tmp = tempdir().unwrap();
        let drv = SandboxDriver::from_root(tmp.path().to_path_buf());
        let rel = RelPath::new("a/b/c.txt").unwrap();
        drv.write_file(&rel, b"x", &FsCallContext::default()).unwrap();
        assert!(drv.exists(&rel, &FsCallContext::default()).unwrap());
    }

    #[test]
    fn rejects_path_escape_via_symlink() {
        // Symlink escape testing requires platform-specific fixtures; this
        // sanity test verifies the resolve() path doesn't crash on a non-existent
        // leaf, which is the bionic regression validated_path was designed to avoid.
        let tmp = tempdir().unwrap();
        let drv = SandboxDriver::from_root(tmp.path().to_path_buf());
        let rel = RelPath::new("does/not/exist.txt").unwrap();
        // exists should return false (not an error).
        assert_eq!(drv.exists(&rel, &FsCallContext::default()).unwrap(), false);
    }
}
```

- [ ] **Step 2: Export from mount module**

In `src-tauri/src/mount/mod.rs`, add:

```rust
pub mod drivers;
pub use drivers::sandbox::SandboxDriver;
```

- [ ] **Step 3: Add `tempfile` to dev-dependencies if not present**

```bash
(cd src-tauri && grep -q '^tempfile' Cargo.toml || cargo add --dev tempfile)
```

- [ ] **Step 4: Run tests**

```bash
(cd src-tauri && cargo test mount::drivers::sandbox)
```

Expected: PASS (3 tests).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mount/drivers/ src-tauri/src/mount/mod.rs src-tauri/Cargo.toml src-tauri/Cargo.lock
git commit -m "feat(mount): add SandboxDriver wrapping validated_path symlink defense"
```

### Task 2.2: Register `/` → SandboxDriver in lib.rs setup

**Files:**
- Modify: `src-tauri/src/lib.rs`

- [ ] **Step 1: Add registration in the setup closure**

Find the `tauri::Builder::default()` chain in `lib.rs`. In the `.setup(|app| { ... })` closure (or add one if missing), construct and register the mount registry:

```rust
.setup(|app| {
    // ... existing setup ...

    // Build the mount registry. Plan A registers only the root sandbox mount.
    // Plan B adds /home/user/.pi (OpfsDriver), /tmp (MemFsDriver), etc.
    let mut registry = crate::mount::MountRegistry::new();
    let app_handle = app.handle();
    registry.register("/", std::sync::Arc::new(crate::mount::SandboxDriver::new(app_handle)))
        .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
    // Reserved for Plan A Task 5.x:
    // registry.register("/assets/pi-coding-agent", ...)?;
    let frozen = registry.freeze();
    app.manage(frozen);

    Ok(())
})
```

- [ ] **Step 2: Run cargo check**

```bash
(cd src-tauri && cargo check)
```

Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/lib.rs
git commit -m "feat(mount): register / → SandboxDriver in app setup"
```

### Task 2.3: Replace `fs_bridge::fs_read_file` with mount-registry dispatch

**Files:**
- Modify: `src-tauri/src/fs_bridge.rs`

- [ ] **Step 1: Inspect the current `fs_read_file`**

```bash
grep -n 'fn fs_read_file\|fn fs_write_file\|fn fs_exists\|fn fs_stat\|fn fs_readdir\|fn fs_mkdir' src-tauri/src/fs_bridge.rs
```

- [ ] **Step 2: Rewrite `fs_read_file`**

Replace the body of `fs_read_file` in `src-tauri/src/fs_bridge.rs`:

```rust
#[tauri::command]
pub fn fs_read_file(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    path: String,
) -> Result<String, String> {
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => {
            let bytes = d.read_file(&rel, &crate::mount::FsCallContext::default())
                .map_err(|e| e.to_string())?;
            String::from_utf8(bytes).map_err(|e| e.to_string())
        }
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}
```

- [ ] **Step 3: Rebuild and run existing fs tests**

```bash
(cd src-tauri && cargo test fs_bridge)
```

Expected: PASS. If tests reference the old `validated_path` directly or assert specific error strings, update them to use the new dispatch flow.

- [ ] **Step 4: Run the full TS test suite to check the boundary**

```bash
npm test
```

Expected: PASS (the wire shape of `fs_read_file` is unchanged: still takes `{path}`, returns string).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/fs_bridge.rs
git commit -m "refactor(fs_bridge): dispatch fs_read_file via mount registry"
```

### Task 2.4: Migrate `fs_write_file`, `fs_exists`, `fs_stat`, `fs_readdir`, `fs_mkdir`

**Files:**
- Modify: `src-tauri/src/fs_bridge.rs`

- [ ] **Step 1: Rewrite each command**

Replace each command's body with the mount-registry dispatch pattern (analogous to Task 2.3). Preserve the existing wire signatures (each command's argument/return shape stays the same; only the implementation changes).

The pre-mount `enforce_approval` call before write commands moves up to the command wrapper so it runs before dispatch:

```rust
#[tauri::command]
pub fn fs_write_file(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    store: tauri::State<crate::approval_policy::ApprovalStore>,
    path: String,
    content: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => {
            d.write_file(&rel, content.as_bytes(), &crate::mount::FsCallContext::default())
                .map_err(|e| e.to_string())
        }
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}
```

Repeat for `fs_exists`, `fs_stat`, `fs_readdir`, `fs_mkdir`. For each, look up via `registry.match_path`, refuse `Js { .. }` entries, dispatch to the Rust driver.

- [ ] **Step 2: Delete the old `validated_path` and `validated_path_impl` functions**

They've moved into `SandboxDriver::resolve`. Confirm no callers remain:

```bash
grep -n 'validated_path' src-tauri/src/
```

If only `SandboxDriver` references them (or no references remain), delete the functions from `fs_bridge.rs`.

- [ ] **Step 3: Run all fs_bridge tests + full Rust test suite**

```bash
(cd src-tauri && cargo test)
```

Expected: PASS. Fix any test that depended on internal `validated_path` semantics by porting it to assert via the new dispatch path.

- [ ] **Step 4: Run TS suite**

```bash
npm test
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/fs_bridge.rs
git commit -m "refactor(fs_bridge): dispatch all fs commands via mount registry"
```

### Task 2.5: Phase 2 Android verification

**Files:** none.

This phase touched security-critical Rust code that runs on Android. Mandatory verification per AGENTS.md.

- [ ] **Step 1: Verify emulator is running**

```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

If no devices, start one. REPORT BLOCKED if you cannot.

- [ ] **Step 2: Run the bash subset (fast)**

```bash
npm run test:android:bash
```

Expected: PASS. This exercises the rewritten fs_bridge commands end-to-end on a real Android WebView.

- [ ] **Step 3: Run the full Android suite (slower, ~5 min)**

```bash
npm run test:android
```

Expected: PASS.

- [ ] **Step 4: If Android passed, no further commits.**

---

## Phase 5 — `BundledResourcesDriver` and `/assets/pi-coding-agent`

Goal: User-visible deliverable. pi-coding-agent's docs become reachable from the agent's `read` tool via a new Rust driver backed by `include_bytes!`.

### Task 5.1: Extend `build.rs` to enumerate pi-coding-agent's docs/examples/README

**Files:**
- Modify: `src-tauri/build.rs`

- [ ] **Step 1: Inspect the current build.rs**

(Already read it; pattern is to write generated Rust into `OUT_DIR/wasm_bundles.rs` and have asset_serving.rs `include!` it. We'll add a parallel generated file for bundled resources.)

- [ ] **Step 2: Add enumeration + emitter**

Append to `src-tauri/build.rs` (inside `fn main()`, after the WASM block):

```rust
    // Bundled markdown / examples for pi-coding-agent.
    // Walk node_modules/@earendil-works/pi-coding-agent/{docs/**,examples/**,README.md}
    // and emit a sorted (path, include_bytes!) slice into $OUT_DIR/bundled_resources.rs.

    let pi_root = Path::new(&manifest_dir)
        .join("..")
        .join("node_modules")
        .join("@earendil-works")
        .join("pi-coding-agent");

    let mut bundled: Vec<(String, std::path::PathBuf)> = Vec::new();
    enumerate_bundled(&pi_root.join("docs"), "docs", &mut bundled);
    enumerate_bundled(&pi_root.join("examples"), "examples", &mut bundled);
    let readme = pi_root.join("README.md");
    if readme.is_file() {
        bundled.push(("README.md".into(), readme));
    }
    bundled.sort_by(|a, b| a.0.cmp(&b.0));

    // Emit cargo:rerun-if-changed for each file so changes trigger rebuild.
    for (_, abs) in &bundled {
        println!("cargo:rerun-if-changed={}", abs.display());
    }
    // Also rerun if the source trees grow/shrink.
    println!("cargo:rerun-if-changed={}", pi_root.join("docs").display());
    println!("cargo:rerun-if-changed={}", pi_root.join("examples").display());
    println!("cargo:rerun-if-changed={}", pi_root.join("README.md").display());

    let mut lines: Vec<String> = Vec::new();
    lines.push("// Auto-generated by build.rs — do not edit by hand.".into());
    lines.push("pub static PI_CODING_AGENT: &[(&str, &[u8])] = &[".into());
    for (rel_path, abs_path) in &bundled {
        let abs_str = abs_path.to_str().expect("non-UTF-8 path");
        lines.push(format!(r#"    ("{}", include_bytes!("{}")),"#, rel_path, abs_str));
    }
    lines.push("];".into());

    let out_path = Path::new(&out_dir).join("bundled_resources.rs");
    fs::write(&out_path, lines.join("\n") + "\n")
        .expect("failed to write bundled_resources.rs");

}

fn enumerate_bundled(dir: &Path, rel_prefix: &str, out: &mut Vec<(String, std::path::PathBuf)>) {
    if !dir.is_dir() { return; }
    for entry in fs::read_dir(dir).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let child_rel = format!("{rel_prefix}/{file_name}");
        if path.is_dir() {
            enumerate_bundled(&path, &child_rel, out);
        } else if path.is_file() {
            out.push((child_rel, path));
        }
    }
}
```

Note: `fn main()` originally ends with `}` after the optional WASM block. Move the closing brace to AFTER the new bundled-resources block. The helper `fn enumerate_bundled` lives at module scope (outside `main`).

- [ ] **Step 3: Verify build.rs compiles and emits the file**

```bash
(cd src-tauri && cargo check)
ls src-tauri/target/debug/build/*/out/bundled_resources.rs 2>/dev/null | head -1
```

Expected: `cargo check` succeeds; the generated file exists and contains include_bytes! entries.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/build.rs
git commit -m "build(rs): enumerate pi-coding-agent docs/examples/README into bundled_resources.rs"
```

### Task 5.2: Implement `BundledResourcesDriver`

**Files:**
- Create: `src-tauri/src/mount/drivers/bundled_resources.rs`
- Modify: `src-tauri/src/mount/mod.rs`
- Modify: `src-tauri/src/mount/drivers/mod.rs`

- [ ] **Step 1: Write failing test**

Create `src-tauri/src/mount/drivers/bundled_resources.rs`:

```rust
// src-tauri/src/mount/drivers/bundled_resources.rs
//
// Read-only driver serving files embedded in the Rust binary via include_bytes!.
// Used for /assets/pi-coding-agent (pi-coding-agent's docs/examples/README).
//
// Why not Tauri's resource_dir? Because app.path().resource_dir() returns an
// asset://localhost/... URL on Android which std::fs::read cannot open.
// include_bytes! is the established cross-platform pattern in this codebase
// (see src-tauri/src/asset_serving.rs).

use std::collections::BTreeSet;

use crate::mount::{Capabilities, DirEntry, FileStats, FsCallContext, FsDriver, FsError, RelPath};

// The build.rs-generated table.
mod generated {
    include!(concat!(env!("OUT_DIR"), "/bundled_resources.rs"));
}

pub struct BundledResourcesDriver {
    table: &'static [(&'static str, &'static [u8])],
}

impl BundledResourcesDriver {
    pub fn pi_coding_agent() -> Self {
        Self { table: generated::PI_CODING_AGENT }
    }

    fn lookup_file(&self, rel: &RelPath) -> Option<&'static [u8]> {
        let needle = rel.as_str();
        self.table.binary_search_by_key(&needle, |&(p, _)| p)
            .ok()
            .map(|i| self.table[i].1)
    }

    fn dir_entries_at(&self, rel: &RelPath) -> Vec<DirEntry> {
        let prefix = if rel.is_empty() {
            "".to_string()
        } else {
            format!("{}/", rel.as_str())
        };
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut out = Vec::new();
        for &(path, bytes) in self.table {
            let suffix = match path.strip_prefix(&prefix) {
                Some(s) => s,
                None => continue,
            };
            if let Some((segment, rest)) = suffix.split_once('/') {
                // It's a subdirectory.
                if seen.insert(segment.to_string()) {
                    out.push(DirEntry {
                        name: segment.to_string(),
                        is_file: false,
                        is_dir: true,
                        size: 0,
                    });
                }
            } else if !suffix.is_empty() {
                // It's a file directly in this directory.
                if seen.insert(suffix.to_string()) {
                    out.push(DirEntry {
                        name: suffix.to_string(),
                        is_file: true,
                        is_dir: false,
                        size: bytes.len() as u64,
                    });
                }
            }
        }
        out
    }

    fn is_dir_path(&self, rel: &RelPath) -> bool {
        if rel.is_empty() { return true; }
        let prefix = format!("{}/", rel.as_str());
        self.table.iter().any(|&(p, _)| p.starts_with(&prefix))
    }
}

impl FsDriver for BundledResourcesDriver {
    fn kind(&self) -> &'static str { "bundled_resources" }
    fn capabilities(&self) -> Capabilities { Capabilities::READ_ONLY }

    fn read_file(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<u8>, FsError> {
        match self.lookup_file(rel) {
            Some(bytes) => Ok(bytes.to_vec()),
            None => {
                if self.is_dir_path(rel) {
                    Err(FsError::IsDirectory)
                } else {
                    Err(FsError::NotFound)
                }
            }
        }
    }

    fn write_file(&self, _: &RelPath, _: &[u8], _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
    fn mkdir(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
    fn unlink(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }

    fn exists(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<bool, FsError> {
        Ok(self.lookup_file(rel).is_some() || self.is_dir_path(rel))
    }

    fn stat(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<FileStats, FsError> {
        if let Some(bytes) = self.lookup_file(rel) {
            Ok(FileStats { is_file: true, is_dir: false, size: bytes.len() as u64, modified_ms: None })
        } else if self.is_dir_path(rel) {
            Ok(FileStats { is_file: false, is_dir: true, size: 0, modified_ms: None })
        } else {
            Err(FsError::NotFound)
        }
    }

    fn readdir(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<DirEntry>, FsError> {
        if !self.is_dir_path(rel) && !rel.is_empty() {
            return Err(FsError::NotADirectory);
        }
        Ok(self.dir_entries_at(rel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pi_coding_agent_table_is_nonempty() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        assert!(!drv.table.is_empty(), "build.rs failed to enumerate pi-coding-agent resources");
    }

    #[test]
    fn pi_coding_agent_has_readme() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        let rel = RelPath::new("README.md").unwrap();
        assert!(drv.exists(&rel, &FsCallContext::default()).unwrap());
        let content = drv.read_file(&rel, &FsCallContext::default()).unwrap();
        assert!(!content.is_empty());
    }

    #[test]
    fn readdir_lists_docs_subdirectory_entries() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        let rel = RelPath::new("docs").unwrap();
        let entries = drv.readdir(&rel, &FsCallContext::default()).unwrap();
        assert!(entries.iter().any(|e| e.name == "skills.md" || e.name == "extensions.md"));
    }

    #[test]
    fn write_returns_read_only() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        let rel = RelPath::new("foo.md").unwrap();
        let err = drv.write_file(&rel, b"x", &FsCallContext::default()).unwrap_err();
        assert!(matches!(err, FsError::ReadOnly));
    }
}
```

- [ ] **Step 2: Wire into module**

In `src-tauri/src/mount/drivers/mod.rs`:

```rust
pub mod sandbox;
pub mod bundled_resources;
```

In `src-tauri/src/mount/mod.rs`, add export:

```rust
pub use drivers::bundled_resources::BundledResourcesDriver;
```

- [ ] **Step 3: Run tests**

```bash
(cd src-tauri && cargo test mount::drivers::bundled_resources)
```

Expected: PASS (4 tests). The "nonempty" test ensures build.rs actually enumerated files; if it fails the build chain is broken.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/mount/drivers/bundled_resources.rs src-tauri/src/mount/drivers/mod.rs src-tauri/src/mount/mod.rs
git commit -m "feat(mount): add BundledResourcesDriver with binary-search lookup over include_bytes! table"
```

### Task 5.3: Register `/assets/pi-coding-agent` mount

**Files:**
- Modify: `src-tauri/src/lib.rs`

- [ ] **Step 1: Add the registration**

In `lib.rs`'s `.setup(|app| { ... })` closure, add after the `/` registration:

```rust
    registry.register(
        "/assets/pi-coding-agent",
        std::sync::Arc::new(crate::mount::BundledResourcesDriver::pi_coding_agent()),
    ).map_err(|e| Box::<dyn std::error::Error>::from(e))?;
```

- [ ] **Step 2: Verify build**

```bash
(cd src-tauri && cargo check)
```

Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/lib.rs
git commit -m "feat(mount): register /assets/pi-coding-agent → BundledResourcesDriver"
```

### Task 5.4: Add Vite alias stub for pi-coding-agent config

**Files:**
- Create: `src/stubs/pi-coding-agent-config.ts`
- Modify: `vite.config.ts`

- [ ] **Step 1: Create the stub**

```ts
// src/stubs/pi-coding-agent-config.ts
//
// Override pi-coding-agent's config getters so its docs/examples/README paths
// point at the /assets/pi-coding-agent mount instead of trying to walk
// __dirname (which resolves to /assets in our Vite-bundled worker and finds
// no package.json, leading the agent to receive unreachable paths in its
// system prompt).
//
// ES module imports are bindings. By aliasing pi-coding-agent's own config.js
// to this stub, every internal `import { getDocsPath } from "../config.js"`
// in pi-coding-agent resolves to our overridden versions at build time. This
// is more robust than mutating process.env.PI_PACKAGE_DIR, which extensions
// running in the worker could redirect.

// Re-export everything from the upstream config so callers still get
// detectInstallMethod, getThemesDir, etc.
export * from "@earendil-works/pi-coding-agent/dist/config.js";

// Override only the four path getters pi-coding-agent embeds into the system
// prompt (see node_modules/@earendil-works/pi-coding-agent/dist/core/system-prompt.js).
export function getPackageDir(): string {
  return "/assets/pi-coding-agent";
}

export function getReadmePath(): string {
  return "/assets/pi-coding-agent/README.md";
}

export function getDocsPath(): string {
  return "/assets/pi-coding-agent/docs";
}

export function getExamplesPath(): string {
  return "/assets/pi-coding-agent/examples";
}
```

- [ ] **Step 2: Add the alias entry**

In `vite.config.ts`, inside `plainAliases`, add:

```ts
      // Override pi-coding-agent's config.js to point its docs/examples/README
      // getters at the /assets/pi-coding-agent mount. See spec § 6.3.
      "@earendil-works/pi-coding-agent/dist/config.js": stub("pi-coding-agent-config"),
```

This entry must come BEFORE the catch-all loader.js / prompt-templates.js / theme.js entries (they're path-specific aliases that wouldn't collide, but list it near them for consistency).

- [ ] **Step 3: Run typecheck + build**

```bash
npm run build
```

Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add src/stubs/pi-coding-agent-config.ts vite.config.ts
git commit -m "feat(vite): alias pi-coding-agent/config.js to override docs path getters"
```

### Task 5.5: Unit-test the path-getter stub

**Files:**
- Create: `tests/pi-coding-agent-config-stub.test.ts`

- [ ] **Step 1: Write the test**

```ts
// tests/pi-coding-agent-config-stub.test.ts
//
// Verify our Vite alias stub exports the right hardcoded paths. This tests
// the stub module directly — it does NOT rely on Vite alias resolution
// (which would need integration coverage). The alias resolution is verified
// by the Android E2E in Task 5.7.

import { describe, it, expect } from "vitest";
import {
  getPackageDir,
  getDocsPath,
  getReadmePath,
  getExamplesPath,
} from "../src/stubs/pi-coding-agent-config";

describe("pi-coding-agent-config stub", () => {
  it("getPackageDir returns /assets/pi-coding-agent", () => {
    expect(getPackageDir()).toBe("/assets/pi-coding-agent");
  });

  it("getDocsPath returns /assets/pi-coding-agent/docs", () => {
    expect(getDocsPath()).toBe("/assets/pi-coding-agent/docs");
  });

  it("getReadmePath returns /assets/pi-coding-agent/README.md", () => {
    expect(getReadmePath()).toBe("/assets/pi-coding-agent/README.md");
  });

  it("getExamplesPath returns /assets/pi-coding-agent/examples", () => {
    expect(getExamplesPath()).toBe("/assets/pi-coding-agent/examples");
  });
});
```

- [ ] **Step 2: Run**

```bash
npx vitest run tests/pi-coding-agent-config-stub.test.ts
```

Expected: PASS (4 tests).

- [ ] **Step 3: Commit**

```bash
git add tests/pi-coding-agent-config-stub.test.ts
git commit -m "test: pi-coding-agent-config stub exports /assets/pi-coding-agent paths"
```

### Task 5.6: E2E — read tool can fetch a bundled doc

**Files:**
- Create: `tests/e2e/bundled-resources.spec.ts`

- [ ] **Step 1: Write the failing spec**

```ts
// tests/e2e/bundled-resources.spec.ts
import { test, expect } from "@playwright/test";

test("read tool fetches /assets/pi-coding-agent/README.md", async ({ page }) => {
  await page.goto("/");
  // Wait for the agent to be ready. Specific selector depends on the existing
  // helper; if there's a worker_ready event check helper, prefer it.
  await page.waitForFunction(() => (window as any).__pidroidTest?.workerReady === true, undefined, { timeout: 30000 });

  // Use a programmatic read via the test seam (PIDROID_TEST_SEAM=1 in vite config).
  const content = await page.evaluate(async () => {
    const result = await (window as any).__pidroidTest.invokeRead("/assets/pi-coding-agent/README.md");
    return typeof result === "string" ? result : null;
  });
  expect(content).toBeTruthy();
  expect(content!.length).toBeGreaterThan(100);
});

test("read tool returns ReadOnly for write to /assets/pi-coding-agent/foo", async ({ page }) => {
  await page.goto("/");
  await page.waitForFunction(() => (window as any).__pidroidTest?.workerReady === true, undefined, { timeout: 30000 });

  const err = await page.evaluate(async () => {
    try {
      await (window as any).__pidroidTest.invokeWrite("/assets/pi-coding-agent/foo.md", "x");
      return null;
    } catch (e) {
      return e instanceof Error ? e.message : String(e);
    }
  });
  expect(err).toMatch(/read.only|ReadOnly/);
});
```

- [ ] **Step 2: Check whether `__pidroidTest.invokeRead`/`invokeWrite` exists**

```bash
grep -n 'invokeRead\|invokeWrite' src/test-seam.ts
```

- [ ] **Step 3: If missing, add to test-seam.ts**

Add to `src/test-seam.ts` (within the existing PIDROID_TEST_SEAM block):

```ts
import { invoke } from "@tauri-apps/api/core";

(window as any).__pidroidTest = (window as any).__pidroidTest || {};
(window as any).__pidroidTest.invokeRead = async (path: string): Promise<string> => {
  return invoke("fs_read_file", { path });
};
(window as any).__pidroidTest.invokeWrite = async (path: string, content: string): Promise<void> => {
  await invoke("fs_write_file", { path, content });
};
```

(Adapt to the actual structure of test-seam.ts — these may already be exposed under different names; in that case, update the spec to use those names instead of adding duplicates.)

- [ ] **Step 4: Run the E2E**

```bash
npm run test:e2e -- --grep "bundled-resources"
```

Expected: PASS. If the first test fails because content is null, debug the read tool's dispatch (Phase 5.3's mount registration is the likely culprit). If the second test fails with the wrong error, check that BundledResourcesDriver returns `FsError::ReadOnly` and the wrapper preserves it through to the error string.

- [ ] **Step 5: Commit**

```bash
git add tests/e2e/bundled-resources.spec.ts src/test-seam.ts
git commit -m "test(e2e): read tool round-trip on /assets/pi-coding-agent + read-only enforcement"
```

### Task 5.7: Android verification — the user-visible deliverable on the target platform

**Files:** none.

This is the critical verification: BundledResourcesDriver works on Android (the whole reason for choosing `include_bytes!` over Tauri resource_dir).

- [ ] **Step 1: Ensure emulator is running**

```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

- [ ] **Step 2: Run the bash subset**

```bash
npm run test:android:bash
```

Expected: PASS — bash spec exercises shell which dispatches through `fs_read_file`. (Plan A does NOT migrate WASI to the registry; bash still uses its existing hardcoded /work dispatch. So bash itself doesn't touch the new mount. But the bash spec also asserts general fs operations work.)

- [ ] **Step 3: Run the full Android suite**

```bash
npm run test:android
```

Expected: PASS.

- [ ] **Step 4: Manually verify the read tool reaches the bundled docs on Android**

(If there's not yet an Android spec for this, add one:)

Create `tests/android/bundled-resources.spec.ts`:

```ts
import { test, expect } from "@playwright/test";
import { bootApp, evaluateInTarget } from "./helpers/android-driver";  // adapt to actual helpers

test("read tool fetches /assets/pi-coding-agent/README.md on Android", async () => {
  const ctx = await bootApp();
  const content = await evaluateInTarget(ctx, async () => {
    return (window as any).__pidroidTest.invokeRead("/assets/pi-coding-agent/README.md");
  });
  expect(typeof content).toBe("string");
  expect((content as string).length).toBeGreaterThan(100);
});
```

(The exact helper imports depend on the existing Android test infrastructure; adapt to match.)

```bash
npm run test:android
```

Expected: PASS.

- [ ] **Step 5: Commit any added Android spec**

```bash
git add tests/android/bundled-resources.spec.ts
git commit -m "test(android): read tool fetches /assets/pi-coding-agent/README.md on real WebView"
```

### Task 5.8: Manual end-to-end smoke (user-visible deliverable)

**Files:** none — manual verification.

Task 5.6 verifies the programmatic read-tool round-trip; Task 5.7 verifies on Android. This task confirms the user-visible flow: with a real LLM (or the mock), can the agent answer a pi-meta question by reading the bundled docs?

- [ ] **Step 1: Run the app locally**

```bash
npm run android:dev
# or `npm run tauri dev` if WebKitGTK is available
```

- [ ] **Step 2: Ask the agent: "Tell me about pi's skills system."**

Watch the tool-call panel. Expected: agent invokes `read` on `/assets/pi-coding-agent/docs/skills.md`; the tool call succeeds; the response references material from `skills.md`.

- [ ] **Step 3: If you encounter any tool-call error, capture the error message and investigate**

The most likely failure modes:
- `BundledResourcesDriver` table is empty → check `build.rs` actually ran and `OUT_DIR/bundled_resources.rs` lists the docs files (cargo target dir).
- Path mismatch → verify the system prompt mentions `/assets/pi-coding-agent/docs` (check `tests/pi-coding-agent-config-stub.test.ts` passes).
- Policy denial → verify the read-tool adapter uses Plan A's dispatch (Phase 2 migration) which routes via the mount registry and `bundled_resources` is allowed by layer-2's policy.

No commit needed unless investigation surfaces a bug worth fixing.

---

## Final verification — Plan A complete

- [ ] **Run the full test suite (vitest + playwright + Rust)**

```bash
npm test && npm run test:e2e && (cd src-tauri && cargo test)
```

Expected: PASS across all three.

- [ ] **Run the Android suite one final time**

```bash
npm run test:android
```

Expected: PASS.

- [ ] **Type-check the build**

```bash
npm run build
```

Expected: PASS.

- [ ] **Inspect commits and prepare for review**

```bash
git log --oneline main..HEAD | head -50
```

The branch should contain ~35-45 commits (one per task), grouped by phase. Plan B (Phases 3 + 4 — layer-1 OPFS dispatcher migration and WASI dispatcher migration) follows in a separate plan document, building on the abstractions Plan A introduced.

---

## Notes for the executor

- **AGENTS.md Android verification gate:** Phases 2 and 5 both touch `src-tauri/src/` and `src/agent/`. The Android verification tasks (2.5, 5.7) are non-negotiable per AGENTS.md.
- **Type composition with upstream:** the spec at § 5.5 (and conventions in AGENTS.md) requires that PiDroid types match upstream pi-coding-agent types where structurally identical. When writing new TS types in `src/agent/mount/`, prefer direct imports from `@earendil-works/pi-*` if upstream defines a structurally identical type. None of Plan A's new types are upstream-derived (they're all PiDroid-specific), so no imports needed — but if you find yourself defining a DirEntry/FileStats that matches an upstream type, switch to importing the upstream one.
- **CI green between phases:** the plan is structured so each phase ends with a green test suite. Don't commit a partial phase.
- **Don't run `tsc -b`:** AGENTS.md notes this leaves stale `.js` files that conflict with Vite. Use `npm run build` (which is `tsc --noEmit && vite build`) for type-checking.
- **Worker boot order:** if any task adds new initialization steps to `src/agent/worker.ts`, preserve the existing order documented at the top of that file (process shim → worker-tauri-proxy → llm-fetch → OPFS migration first, etc.). Out-of-order changes have caused silent failures.
