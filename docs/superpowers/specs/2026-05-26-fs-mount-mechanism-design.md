# Filesystem Mount Mechanism Spec

**Date:** 2026-05-26
**Status:** Draft (design approved by the user; implementation plan to follow)
**Scope:** A primitive mount mechanism that unifies the three parallel filesystem layers in PiDroid (OPFS-backed `node:fs` stub, Tauri `fs_bridge`, WASI) under a single declarative mount table. Drivers can be Rust-side (Tauri sandbox, Tauri resource dir) or JS-side (OPFS, MemFS). v1 also fixes the longstanding overlap between the OPFS namespace and the agent's sandbox namespace, and ships `/assets/pi-coding-agent` so pi-coding-agent's bundled docs become reachable from the agent's `read` tool.

## 1. Context

### 1.1 The triggering bug

pi-coding-agent's `buildSystemPrompt` ([`node_modules/@earendil-works/pi-coding-agent/dist/core/system-prompt.js:94-101`](../../../node_modules/@earendil-works/pi-coding-agent/dist/core/system-prompt.js)) embeds three package-relative paths into the system prompt:

```
- Main documentation: ${readmePath}        // getReadmePath()    → <pkg>/README.md
- Additional docs:    ${docsPath}          // getDocsPath()      → <pkg>/docs
- Examples:           ${examplesPath}      // getExamplesPath()  → <pkg>/examples
```

These getters call `getPackageDir()` ([`config.js:260-284`](../../../node_modules/@earendil-works/pi-coding-agent/dist/config.js)) which walks up from `__dirname` looking for `package.json`, with `PI_PACKAGE_DIR` as an escape hatch. In PiDroid's Vite-bundled worker, `__dirname` resolves to something like `/assets` (the bundled worker chunk's URL pathname), the OPFS-backed `existsSync` stub never finds `package.json`, and the walk falls back to returning `__dirname` itself. The system prompt therefore tells the agent docs live at `/assets/docs/extensions.md` etc., and when the agent's `read` tool tries to fetch them, Rust's `fs_read_file` resolves to `<app_data_dir>/assets/docs/extensions.md` — a path that doesn't exist.

We could fix this single bug by setting `PI_PACKAGE_DIR` and either (a) writing the docs into the sandbox at boot or (b) special-casing a `/pi-package` prefix in Rust to serve from Tauri's resource dir. Both are point solutions for a structural problem.

### 1.2 The structural problem

PiDroid has **three parallel filesystem layers**, each with its own hardcoded dispatch:

1. **Layer 1 — OPFS-backed `node:fs` stub** ([`src/stubs/node-fs.ts`](../../../src/stubs/node-fs.ts)). Serves pi-coding-agent's internal sync I/O. Everything routes to OPFS.
2. **Layer 2 — Tauri `fs_bridge`** ([`src-tauri/src/fs_bridge.rs`](../../../src-tauri/src/fs_bridge.rs)). Serves the agent's `read`/`edit`/`write`/`grep`/`find`/`ls` tool calls. Everything routes to `app_data_dir`.
3. **Layer 3 — WASI** ([`src/agent/wasi-fs-tauri.ts`](../../../src/agent/wasi-fs-tauri.ts) + [`wasi-fs-memfs.ts`](../../../src/agent/wasi-fs-memfs.ts)). Serves bash subshells. Hardcoded dispatch: `/tmp/...` → MemFS, `/work/...` → Tauri `fs_bridge`, else ERRNO.

Layers 1 and 2 see **different filesystems at the same paths**. `readFileSync("/home/user/.pi/agent/sessions/foo.jsonl")` from pi-coding-agent's `SessionManager` reads from OPFS. `read("/home/user/.pi/agent/sessions/foo.jsonl")` from the agent's `read` tool resolves to `<app_data_dir>/home/.../foo.jsonl` and gets ENOENT. Same path, different contents. No collisions today only because the agent never tries to read OPFS paths — but the design is unsound, and any new code that crosses layers can introduce silent corruption.

Layer 3's hardcoded `/work` and `/tmp` checks are an implicit mount table — already shaped like the abstraction this spec proposes, just not generalized.

### 1.3 Goals

- One declarative mount table, source of truth in Rust, applied consistently across all three layers.
- Pluggable drivers, including JS-side drivers, with a clear security model.
- Unify the namespace: one virtual filesystem visible to every layer.
- Solve the triggering bug by mounting pi-coding-agent's bundled docs at `/assets/pi-coding-agent`.
- Capability-based dispatch so path validation lives in one place, not scattered across every fs command.

### 1.4 Non-goals (v1)

- Runtime mount registration. The design supports it; the implementation defers it.
- Async access to OPFS from the agent. The OpfsDriver implements sync (for pi-coding-agent's internal use) only. Layer 2 and layer 3 dispatch policies exclude `js:opfs`, refusing OPFS access via the agent's tool channel and bash subshells.
- JSON-configured mounts. Rust setup code only.
- Per-mount capability overrides (mounting the same driver with different capabilities at different prefixes).
- Overlay mounts (two drivers serving the same prefix).
- A dedicated UI for inspecting mounts (audit log is emitted as a diagnostic event; the existing `DiagnosticsView` surfaces it).

## 2. Architecture

A Rust-side **`MountRegistry`** is built at app setup, registered with mounts, then frozen. The frozen registry is stored in Tauri's `State` for use by fs commands. The registry is the single source of truth for path → driver mapping.

Mount entries declare a `driver_kind`. Rust-side driver kinds (`sandbox`, `bundled_resources`) hold a direct `Arc<dyn FsDriver>`. JS-side driver kinds (`js:opfs`, `js:memfs`) hold only a `driver_id`; the actual driver impl lives in the worker, registered against the same id.

At worker boot, the worker fetches a frozen **mount snapshot** via `invoke("list_mounts")`. The snapshot is consumed by:

- **Layer 1 (sync) dispatcher** ([`src/stubs/node-fs.ts`](../../../src/stubs/node-fs.ts)) — pi-coding-agent's internal sync calls
- **Layer 2 (async, read-tool) adapter** ([`src/agent/execution-env-adapter.ts`](../../../src/agent/execution-env-adapter.ts)) — agent's tool calls
- **Layer 3 (async, WASI) dispatcher** ([`src/agent/wasi-fs-tauri.ts`](../../../src/agent/wasi-fs-tauri.ts)) — bash subshells

**Disjoint authority** (security primitive): Rust-driver mounts are authoritative on the Rust side; JS-driver mounts are authoritative on the worker side. They never overlap. If a Rust fs command receives a path matching a JS-only mount, it refuses with an explicit error rather than fall through to a default — the worker is the only place a JS driver is reachable. Likewise, the worker can never trick Rust into serving the wrong driver, because Rust dispatches based on its own copy of the table, not on anything the worker provides.

**Capability-based dispatch**: each driver holds an unforgeable root (a `PathBuf`, a per-process state map, etc.) set at construction and never changed. All file ops are `self.root.join(rel)`. Drivers physically cannot address anything outside their root.

**Separation of driver and layer concerns.** Drivers expose intrinsic capabilities (`{readable, writable}`) and the interfaces they implement (sync, async, both). Drivers do not know which layers may call them. Each layer carries its own **dispatch policy** — a layer-side allowlist of driver kinds it's willing to serve. Layer-side policy is the only place "may layer X talk to mount Y" decisions live; the driver remains agnostic. Two distinct refusal modes follow:

- **Structural unavailability:** the layer cannot physically dispatch (e.g. a sync layer encountering a driver with no sync interface). The layer's dispatcher detects this via interface availability and returns a "no interface for this layer" error.
- **Policy denial:** the layer's allowlist excludes the matched driver kind (e.g. the agent's read-tool layer refusing `js:opfs` in v1). The layer's dispatcher returns a "denied by policy" error with a distinct, security-flavored message.

## 3. Detailed design

### 3.1 Mount entry and registry

```rust
pub struct MountEntry {
    pub prefix: String,           // normalized: "/", "/assets/pi-coding-agent", etc.
    pub driver: DriverHandle,
    pub capabilities: Capabilities,
}

pub enum DriverHandle {
    Rust(Arc<dyn FsDriver>),
    Js { driver_id: String },     // worker dispatches; Rust just records mapping
}

pub struct Capabilities {
    pub readable: bool,
    pub writable: bool,
}
```

There is no `allowed_layers` field. Drivers carry intrinsic capabilities only; layer access is decided by each layer's own dispatch policy (§ 3.3, § 7.3).

`MountRegistry` is built in `lib.rs::run()`:

```rust
let mut registry = MountRegistry::new();
registry.register("/", Arc::new(SandboxDriver::new(&app_handle)))?;
registry.register("/assets/pi-coding-agent", Arc::new(BundledResourcesDriver::pi_coding_agent()))?;
registry.register_js("/home/user/.pi", "opfs", opfs_caps())?;
registry.register_js("/tmp", "memfs", memfs_caps())?;
let registry = registry.freeze();   // -> Arc<FrozenMountRegistry>
app.manage(registry);
```

`register*` enforces:

- Prefix starts with `/`, has no trailing `/` (except `"/"` itself), no `..`, no `\0`, no double slashes
- No exact-duplicate prefix (would shadow ambiguously)
- Nested mounts are allowed (registering `/foo/bar` when `/foo` exists is fine; longest-prefix wins)

After `freeze()`, the registry is immutable. Attempted mutation panics (programmer error). The frozen registry precomputes an O(1) **child-mounts index** for synthetic parent directories (§ 3.5).

### 3.2 Driver interfaces

**Rust:**

```rust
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
```

**`FsCallContext.processId` is dispatcher-owned.** When the WASI layer dispatcher constructs the context for a syscall, it sets `processId` from authoritative host state — concretely, `getProcessState().pid` for the current WASI process — and never from caller-supplied syscall arguments. The extended-syscall channel (which today tunnels JSON through `path_readlink` in [`wasi-fs-tauri.ts`](../../../src/agent/wasi-fs-tauri.ts)) must NOT pass caller-controlled processIds into the dispatcher. Tests in § 9 require this constraint.

`RelPath` is a newtype guaranteeing "no leading slash, no `..`, no `\0`, no double slashes." It is constructable only by the dispatcher. New fs commands cannot forget the `..` check because they cannot obtain a `RelPath` without going through the dispatcher.

`FsError` variants: `NotFound`, `NotSupported`, `ReadOnly`, `PolicyDenied { layer, kind, prefix }`, `NoCompatibleInterface { layer, kind, prefix }`, `IsDirectory`, `NotADirectory`, `PermissionDenied`, `Io(String)`.

**TypeScript (async, mirror for layers 2/3):**

```typescript
interface JsFsDriver {
  readonly capabilities: Capabilities;
  readFile(rel: string, ctx: FsCallContext): Promise<Uint8Array>;
  writeFile(rel: string, content: Uint8Array, ctx: FsCallContext): Promise<void>;
  exists(rel: string, ctx: FsCallContext): Promise<boolean>;
  stat(rel: string, ctx: FsCallContext): Promise<FileStats>;
  readdir(rel: string, ctx: FsCallContext): Promise<DirEntry[]>;
  mkdir(rel: string, ctx: FsCallContext): Promise<void>;
  unlink(rel: string, ctx: FsCallContext): Promise<void>;
}
```

**TypeScript (sync, for layer 1):**

```typescript
interface JsFsDriverSync {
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

A driver may implement either or both. `OpfsDriver` in v1 implements `JsFsDriverSync` only.

```typescript
interface FsCallContext {
  processId?: number;   // present iff the call originated from a WASI process
}
```

Drivers do not receive a `layer` field. A driver that genuinely cares whether it has a process identity (e.g. `MemFsDriver`) inspects `processId` directly; everything else ignores the context.

### 3.3 Per-layer dispatch flow

Each layer instantiates a dispatcher with its own **`LayerDispatchPolicy`** — an explicit allowlist of driver kinds the layer is willing to serve. Layers do not look at any driver-side "who can call me" metadata; they consult their own policy and their own dispatcher knows what interfaces are required (sync vs async).

```rust
pub struct LayerDispatchPolicy {
    pub layer_name: &'static str,         // for error messages: "agent read-tool", "wasi", "opfs-stub"
    pub allowed_kinds: BTreeSet<DriverKindString>,  // e.g. "sandbox", "bundled_resources", "js:memfs"
}
```

Driver kind strings are stable identifiers: `"sandbox"`, `"bundled_resources"`, `"js:opfs"`, `"js:memfs"`, etc.

**Layer 1 (sync) policy (v1):** `{"js:opfs"}`. pi-coding-agent's internal sync I/O lands here.

**Layer 2 (read-tool, async) policy (v1):** `{"sandbox", "bundled_resources", "js:memfs"}`. **Excludes `js:opfs`** — the agent cannot read or write OPFS-backed files via its tool channel. See § 7.4 for the rationale.

**Layer 3 (WASI, async) policy (v1):** `{"sandbox", "bundled_resources", "js:memfs"}`. Same OPFS exclusion as layer 2.

Dispatch flow for any layer:

```
fs_op(path):
  rel = match_and_validate(path, snapshot)      // rejects .. \0 etc., picks the matched mount
  entry = rel.mount_entry
  kind = entry.driver_kind_string()

  // 1. Policy check (security boundary): does THIS layer serve this kind?
  if kind not in policy.allowed_kinds:
    return PolicyDenied(layer_name, kind, prefix)

  // 2. Structural check: does the driver expose an interface this layer can call?
  if !this_layer_can_serve_via_interface(entry):
    return NoCompatibleInterface(layer_name, kind, prefix)

  // 3. Dispatch.
  return dispatch_to_driver(entry, rel.relative, ctx)
```

Step 1 is the security boundary — explicit allowlist, distinct error. Step 2 catches structural impossibility (e.g. layer 1 reaching a Rust driver, layer 2 reaching a sync-only JS driver). Step 3 is the actual driver call.

Worker side:
- Layer 1 dispatches synchronously to a JS driver's `JsFsDriverSync` impl. It never calls Rust (sync invoke from a worker would block).
- Layer 2 dispatches to JS drivers' `JsFsDriver` async impl. For Rust-driver kinds in its policy, it calls `invoke("fs_read_file", ...)` etc., and Rust dispatches via its own registry.
- Layer 3 dispatches the same way as layer 2, but ctx carries the WASI `processId`.

Rust side (when the worker invokes `fs_*` commands):
- Rust's fs commands act as the **Rust-driver dispatcher**. They look up the mount, refuse `Js {..}` entries (the worker is the only place a JS driver can be reached), and dispatch to the matched Rust driver.
- Rust does not need a layer-policy concept because all callers reaching Rust's fs commands are layer 2 or 3, and layer 2/3 will have already enforced their policies before invoking. The Rust-side guard against `Js {..}` is structural (disjoint Rust/JS authority, § 7.2), not policy.

When the worker invokes Rust, Rust's lookup is the **sole** authority for Rust-mount paths; the worker's lookup is the **sole** authority for JS-mount paths. Neither can be tricked into serving the other.

WASI's existing per-syscall mapping (`/tmp` → MemFS, `/work` → fs_bridge) is replaced by snapshot-driven dispatch. `/work` ceases to exist; all paths are under `/` (the SandboxDriver) by default, matching what layers 2 and the rest of the system already see. `/tmp` is mounted as `js:memfs`; the MemFS driver uses `ctx.processId` to find per-process state.

### 3.4 Path normalization and matching

Input paths are normalized before matching:

- Collapse runs of `/` to a single `/`
- Strip trailing `/` (except for `/` itself)
- Reject `..` components, `\0` bytes, and any non-absolute path (no leading `/` → reject)

After normalization, the registry does **longest-prefix-match**. The match yields a `RelPath` (the suffix after the matched prefix, stripped of leading `/`). The dispatcher hands `(driver, RelPath, FsCallContext)` to whoever serves the call.

Mount prefix rules (enforced at register time):

- Starts with `/`
- No trailing `/` (except `"/"` itself, which is the root mount)
- No `..`, `\0`, double slashes
- No exact duplicate registered

### 3.5 Synthetic parent directories

When a path is a strict prefix of one or more mounts but not itself a mount, the dispatcher overlays mount-derived directory entries onto the underlying mount's response. Implementation: `FrozenMountRegistry` precomputes a `child_mounts: HashMap<String, Vec<(SegmentName, DriverKindString)>>` mapping each strict-parent path to its immediate-child segment names plus the driver kind of each child mount.

**Per-layer filtering (confidentiality).** Synthetic entries are filtered by the calling layer's dispatch policy: only child mounts whose `driver_kind` is in the layer's `allowed_kinds` appear. This prevents synthetic parents from leaking the existence of deny-list mounts to a layer that isn't allowed to talk to them. For example, the layer-2 read-tool sees `ls /home/user` return `[]` (no synthetic `.pi` entry) because `js:opfs` is excluded from its policy; the layer-1 OPFS stub sees `[".pi"]` because `js:opfs` is in its policy.

**`readdir(path)`:** `union(underlying_readdir_result, filtered_synthetic_entries)`. If the underlying call returns `NotFound` but filtered synthetic entries exist, return just the synthetic entries (no error). Other underlying errors propagate. Synthetic entries appear as `is_dir: true`.

**`stat(path)`:** if `path` is a strict prefix of any mount the calling layer's policy allows, presents as a directory. If the underlying mount also has a non-dir file at that path, the mount-derived directory wins; the underlying file is shadowed. If only deny-list mounts live under `path`, the layer sees no synthetic directory — `stat` falls through to the underlying mount's response (typically `NotFound`).

**`exists(path)`:** true if EITHER the underlying mount confirms OR any layer-allowed child mount lives under `path`. Deny-list child mounts do not flip `exists` to true.

**Mount points themselves are immutable metadata:**

- `unlink(<mount-prefix>)` → `FsError::PermissionDenied("cannot unlink mount point")`
- `mkdir(<mount-prefix>)` → `FsError::PermissionDenied("mount point already exists")`
- `write_file(<mount-prefix>, ...)` → `FsError::IsDirectory`
- `read_file(<mount-prefix>)` → `FsError::IsDirectory`
- `readdir(<mount-prefix>)` → forwards to the mount's own `readdir` of its root (lists the mount root's contents)

Synthetic entries apply at every layer (1, 2, 3) consistently.

### 3.6 Snapshot wire format

```typescript
interface MountSnapshot {
  version: number;
  entries: MountSnapshotEntry[];   // sorted by prefix length descending
  // precomputed for the worker: parent_path → immediate child mount segment names
  child_mounts: Record<string, string[]>;
}

interface MountSnapshotEntry {
  prefix: string;
  driver_kind: "sandbox" | "bundled_resources" | "js";
  js_driver_id?: string;            // present iff driver_kind === "js"
  capabilities: Capabilities;
}
```

The worker fetches via `invoke("list_mounts")` once at boot, freezes it (`Object.freeze` recursively), and shares it across layers 1/2/3 via a single exported binding. For v1 the snapshot is immutable for the lifetime of the worker. v1.5+ may add a Tauri event for runtime registration; layer-1 callers will need a way to handle the snapshot changing between calls (likely: a versioned snapshot reference plus a "rebuild any sync state derived from the old snapshot" hook).

### 3.7 JS driver registry

```typescript
class JsDriverRegistry {
  registerSync(id: string, driver: JsFsDriverSync): void;
  registerAsync(id: string, driver: JsFsDriver): void;
  getSync(id: string): JsFsDriverSync | undefined;
  getAsync(id: string): JsFsDriver | undefined;
  freeze(): void;
}
```

At worker boot, after constructing drivers and fetching the snapshot, the worker validates that every `js:*` mount whose kind appears in any layer's policy has a matching impl with the interface that layer requires. This catches misconfiguration at boot, not at first use:

```typescript
for (const entry of snapshot.entries) {
  if (entry.driver_kind !== "js") continue;
  const id = entry.js_driver_id!;
  const kindString = `js:${id}`;

  if (layer1Policy.allowedKinds.has(kindString) && !jsDrivers.getSync(id)) {
    throw new Error(`mount ${entry.prefix}: layer-1 policy allows ${kindString} but no sync impl registered`);
  }
  if ((layer2Policy.allowedKinds.has(kindString) || layer3Policy.allowedKinds.has(kindString))
      && !jsDrivers.getAsync(id)) {
    throw new Error(`mount ${entry.prefix}: layer-2/3 policy allows ${kindString} but no async impl registered`);
  }
}
```

A driver kind that no layer's policy allows is registrable without a corresponding interface (the mount is effectively unreachable). That's not an error condition — it would be useful, for example, when staging a future driver behind a feature flag — but it does deserve a startup warning, which the validation emits.

## 4. Built-in drivers

### 4.1 `SandboxDriver` (Rust, kind `"sandbox"`)

Wraps the current `fs_bridge` behavior. Constructor takes `AppHandle`, resolves `app_data_dir` once. All ops are `self.root.join(rel)`. The symlink-canonicalization defense currently in `validated_path` ([`fs_bridge.rs:38-77`](../../../src-tauri/src/fs_bridge.rs)) moves verbatim into this driver — it's the only backend where symlinks are a risk.

Capabilities: `{ readable: true, writable: true }`.

Mount point: `/` (the default mount; everything not under a more-specific mount routes here).

### 4.2 `BundledResourcesDriver` (Rust, kind `"bundled_resources"`)

Read-only driver serving files embedded in the Rust binary at compile time via `include_bytes!`. Holds a `&'static [(RelPath, &'static [u8])]` table generated by `build.rs` (§ 6.1) — a sorted slice of `(path, bytes)` pairs. Lookups are binary search. `write_file`, `mkdir`, `unlink` return `FsError::ReadOnly`.

**Why not Tauri's `resource_dir`?** `app.path().resource_dir()` returns an `asset://localhost/…` URL on Android, which `std::fs::read` cannot open — same constraint as [`src-tauri/src/asset_serving.rs:7-11`](../../../src-tauri/src/asset_serving.rs) documents. `include_bytes!` is the established cross-platform pattern in this codebase. Bytes live in the binary's read-only data segment, mmap'd from the binary file on disk; the OS pages them in on access and pages them out under memory pressure. They do not occupy active heap memory.

`build.rs` enumerates a configured set of source trees (for v1: `node_modules/@earendil-works/pi-coding-agent/{docs/**,examples/**,README.md}`) and generates a Rust module declaring the table:

```rust
// Generated by build.rs into $OUT_DIR/bundled_resources.rs
pub static PI_CODING_AGENT: &[(&str, &[u8])] = &[
    ("README.md", include_bytes!("..../README.md")),
    ("docs/extensions.md", include_bytes!("..../docs/extensions.md")),
    // ... ~30 entries, sorted by path
];
```

`BundledResourcesDriver::pi_coding_agent()` wraps `PI_CODING_AGENT` as a constructor. Future bundled resource sets get their own static tables and constructors.

`readdir` walks the sorted slice for entries whose path starts with `<rel>/` (or `<rel>` for root). `stat` distinguishes files (path matches exactly) from directories (path is a strict prefix of at least one entry). `exists` is the union of those.

Capabilities: `{ readable: true, writable: false }`.

Mount point in v1: `/assets/pi-coding-agent` (see § 6).

### 4.3 `OpfsDriver` (JS, kind `"js:opfs"`, sync only in v1)

Extracts the current OPFS handle pool, shadow tree, deferred write buffer, and primer functions from [`src/stubs/node-fs.ts`](../../../src/stubs/node-fs.ts) into a dedicated driver module. Implements `JsFsDriverSync`. Async interface (`JsFsDriver`) is not implemented in v1; access from layers 2/3 is refused by those layers' dispatch policies, not by anything OpfsDriver does.

Capabilities: `{ readable: true, writable: true }`. (The agent/bash deny is a layer-side policy, not a driver-side capability — see § 7.3.)

Mount point: `/home/user/.pi` (covers everything pi-coding-agent writes — sessions, settings, models cache, extension bundles, approvals ledger; see § 5 for the migration).

### 4.4 `MemFsDriver` (JS, kind `"js:memfs"`, per-process)

Wraps the existing `MemFsRoot` from [`src/agent/wasi-fs-memfs.ts`](../../../src/agent/wasi-fs-memfs.ts). State is per-process via `Map<processId, MemFsRoot>`. Looks up state by `ctx.processId`. If `ctx.processId == null` (e.g. layer 2 read-tool tries to access `/tmp/foo`), throws `"MemFS only addressable from WASI processes"`. WASI process cleanup removes the entry.

`ctx.processId` is set by the WASI dispatcher from `getProcessState().pid` for the currently-executing process — never from caller-supplied syscall arguments. Per § 3.2, this is a security-critical invariant: a WASI process must not be able to read another's `/tmp` by forging a processId through any syscall channel, including the extended-syscall tunnel.

Capabilities: `{ readable: true, writable: true }`. (Reachability from WASI only is a consequence of layer 1's and layer 2's policies not including `js:memfs`, not a driver-side restriction.)

Mount point: `/tmp`.

## 5. Unified namespace and OPFS migration

### 5.1 The status quo

Today, layer 1 and layers 2/3 see different filesystems at the same `/`:

| Path | Layer 1 view (OPFS) | Layer 2/3 view (sandbox) |
|---|---|---|
| `/models.json` | OPFS-stored cached models list | `<app_data_dir>/models.json` (doesn't exist) |
| `/home/user/.pi/agent/sessions/foo.jsonl` | OPFS-stored session JSONL | `<app_data_dir>/home/user/.pi/...` (doesn't exist) |
| `/settings/global.json` | OPFS-stored settings | `<app_data_dir>/settings/global.json` (doesn't exist) |

No collisions today only because the agent never reads OPFS paths via its tools. The structural problem remains: anyone adding code that crosses the layers can introduce silent corruption.

### 5.2 The unified namespace

After v1, one virtual filesystem is visible to every layer:

| Mount prefix | Driver | Contents |
|---|---|---|
| `/` | `SandboxDriver` | Agent's working directory (everything in `app_data_dir`) |
| `/home/user/.pi` | `OpfsDriver` | pi-coding-agent's state (sessions, settings, models cache, extensions, approvals) |
| `/tmp` | `MemFsDriver` | Per-bash-process scratch |
| `/assets/pi-coding-agent` | `BundledResourcesDriver` | pi-coding-agent's bundled docs (`README.md`, `docs/`, `examples/`) |

Pi-coding-agent's `readFileSync("/home/user/.pi/agent/sessions/foo.jsonl")` and (in v1.5+) the agent's `read("/home/user/.pi/agent/sessions/foo.jsonl")` both route to `OpfsDriver` and see the same file. v1 denies the agent's access at lookup; v1.5 will revisit with a deliberate policy (§ 7.3).

### 5.3 Path migrations within OPFS

The OPFS mount serves `/home/user/.pi/*` only. Today's PiDroid-chosen OPFS paths live outside that prefix and must move:

| Current path | New path |
|---|---|
| `/models.json` | `/home/user/.pi/models.json` |
| `/settings/global.json` | `/home/user/.pi/settings/global.json` |
| `/settings/project.json` | `/home/user/.pi/settings/project.json` |
| `/resources/extensions/*.js` | `/home/user/.pi/resources/extensions/*.js` |
| `/extensions/.approvals.json` | `/home/user/.pi/extensions/.approvals.json` |

pi-coding-agent's own session paths (`/home/user/.pi/agent/sessions/*`) are already under the OPFS mount and do not move.

### 5.4 One-shot migration

A migration runs once per install at worker boot, before `OpfsDriver` is registered. OPFS is per-origin shared between the main-thread WebView's worker and the `AgentService`'s service WebView worker, and per [`docs/architecture/foreground-service.md`](../../architecture/foreground-service.md) the in-process worker can boot concurrently with the service worker during the foreground-service permission-denial fallback. To prevent concurrent migrations from corrupting OPFS state, the migration is serialized via the Web Locks API:

```ts
await navigator.locks.request("pidroid-opfs-migration-v1", async () => {
  if (await markerExists()) return;
  for (const [oldPath, newPath] of OLD_TO_NEW) {
    await moveIfExists(oldPath, newPath);  // OPFS async DOM API; no-op if source missing
  }
  await writeMarker();
});
```

Web Locks are origin-scoped and available in both main thread and dedicated workers (Android WebView Chromium 137+, which we already require for JSPI). Whichever worker boots first runs the migration; the other waits for the lock, sees the marker, and no-ops.

Migration code is bounded: ~30 lines, fully testable. Per-path moves are idempotent (no-op when source missing). Marker is written only after all moves complete; a mid-migration crash leaves the marker absent, and the next boot retries under the lock.

Pre-marker users have their data preserved. Fresh installs skip the migration entirely (no old paths to find).

### 5.5 Refactoring layer 1

[`src/stubs/node-fs.ts`](../../../src/stubs/node-fs.ts) is currently both "the OPFS impl" and "the layer 1 entry point." After v1 it becomes a thin sync dispatcher:

- The OPFS handle pool, shadow tree, deferred write buffer, and `initOPFSStub`/`primeSyncHandle` exports extract into `src/agent/fs-drivers/opfs.ts` as `OpfsDriver` (implementing `JsFsDriverSync`).
- `node-fs.ts` exports the same `readFileSync`/`writeFileSync`/`existsSync`/etc. names as today (so callers like `SessionManager` continue to work without changes), but internally each call looks up the mount, checks layer 1's dispatch policy, verifies a sync interface is available, and dispatches.
- Public exports the worker boot relies on (`initOPFSStub`, `primeSyncHandle`, `writeFileSync`) keep their signatures; their bodies become calls into the dispatcher / driver.

## 6. `/assets/pi-coding-agent` integration

This is the user-visible deliverable of v1 — pi-coding-agent's docs become reachable from the agent's `read` tool.

### 6.1 Bundling

`src-tauri/build.rs` enumerates `node_modules/@earendil-works/pi-coding-agent/{docs/**/*.md,examples/**/*,README.md}` at compile time and emits a Rust module at `$OUT_DIR/bundled_resources.rs` declaring:

```rust
pub static PI_CODING_AGENT: &[(&str, &[u8])] = &[
    ("README.md", include_bytes!("..../README.md")),
    ("docs/extensions.md", include_bytes!("..../docs/extensions.md")),
    // ... sorted by path
];
```

`BundledResourcesDriver::pi_coding_agent()` (§ 4.2) wraps this slice. The bytes are part of the Rust binary's read-only data segment — mmap'd from the binary on disk, paged in on demand. No `tauri.conf.json` `bundle.resources` entry needed (and none used, because that path returns `asset://` URLs on Android which `std::fs::read` cannot open).

This is the same pattern [`src-tauri/src/asset_serving.rs`](../../../src-tauri/src/asset_serving.rs) uses for WASM modules. The build.rs additions extend it to a configurable enumeration step.

### 6.2 Mount

```rust
registry.register(
    "/assets/pi-coding-agent",
    Arc::new(BundledResourcesDriver::pi_coding_agent()),
)?;
```

### 6.3 Telling pi-coding-agent

We need pi-coding-agent's `getDocsPath()` / `getReadmePath()` / `getExamplesPath()` / `getPackageDir()` to return `/assets/pi-coding-agent` paths. Pi-coding-agent's own escape hatch is `process.env.PI_PACKAGE_DIR`, but mutating `process.env` from `process-shim.ts` is brittle: extensions running in the worker have full access to `process.env` and could redirect the path, which the system prompt would then quote back to the LLM. We don't want to change `process.env` semantics.

Instead, **Vite alias override.** Add to `vite.config.ts`'s `plainAliases`:

```ts
"@earendil-works/pi-coding-agent/dist/config.js": stub("pi-coding-agent-config"),
```

`src/stubs/pi-coding-agent-config.ts` re-exports everything from the upstream `config.js`, then overrides the four path getters to return hardcoded `/assets/pi-coding-agent` paths:

```ts
export * from "../../node_modules/@earendil-works/pi-coding-agent/dist/config.js";
export function getPackageDir(): string { return "/assets/pi-coding-agent"; }
export function getDocsPath(): string { return "/assets/pi-coding-agent/docs"; }
export function getExamplesPath(): string { return "/assets/pi-coding-agent/examples"; }
export function getReadmePath(): string { return "/assets/pi-coding-agent/README.md"; }
```

ES module imports are bindings; when pi-coding-agent's `system-prompt.js` does `import { getDocsPath } from "../config.js"`, Vite resolves the import to our stub at build time. Pi-coding-agent's code transparently sees our overrides. Extensions cannot mutate them (the bindings are immutable). No `process.env` involved. This matches the existing pattern at [`vite.config.ts:207-216`](../../../vite.config.ts) where other pi-coding-agent module exports are already overridden via alias.

The system prompt then says:

```
- Main documentation: /assets/pi-coding-agent/README.md
- Additional docs:    /assets/pi-coding-agent/docs
- Examples:           /assets/pi-coding-agent/examples
```

When the agent invokes `read("/assets/pi-coding-agent/docs/skills.md")`, layer 2 dispatches via the mount registry → `BundledResourcesDriver` looks up the path in the compile-time table → returns the file content. The triggering bug is fixed.

### 6.4 Note on `/assets` as a synthetic parent

`/assets` is not a mount itself. `ls /assets` succeeds via the synthetic-parent overlay and returns `["pi-coding-agent"]`. `read /assets` returns `FsError::IsDirectory`.

The mount-namespace `/assets` is unrelated to the Vite worker-bundle URL pathname `/assets/worker-HASH.js` from which we originally diagnosed the bug — different namespaces. They never interact at the fs layer because pi-coding-agent doesn't try to read its own bundle source.

## 7. Security model

### 7.1 Capability-based dispatch

- **Mount registry is Rust-only and frozen post-boot.** Built in `lib.rs::run()`, mutated only via `register*` during setup, `freeze()`d before any command runs. Stored in Tauri `State`. No mutation API exposed to commands, extensions, or worker code. Post-freeze mutation panics (programmer error).
- **Drivers hold their own unforgeable root.** Set at construction; never changed. All ops are `self.root.join(rel)`. Drivers physically cannot reach outside their root.
- **`RelPath` is unconstructable except by the dispatcher.** New fs commands cannot forget the `..`/`\0` check because they cannot obtain a `RelPath` without going through the dispatcher. Replaces today's six call sites that all separately invoke `validated_path`.
- **Backend-specific defense in depth stays in the driver that needs it.** `SandboxDriver` keeps symlink canonicalization. `BundledResourcesDriver` (compile-time embedded bytes) and the JS drivers don't need it (no symlinks in their backends).

### 7.2 Disjoint Rust / JS authority

- Rust-driver mounts are authoritative on the Rust side; JS-driver mounts are authoritative on the worker side. The two universes are disjoint.
- If a Rust fs command receives a path matching a JS-only mount, it returns `Err("path under JS-only mount; this Rust command cannot serve it")` — a hard refusal, not a fallback. The worker is the only place a JS driver is reachable.
- The worker cannot trick Rust into serving the wrong driver because Rust dispatches based on its own copy of the table.
- **JS drivers cannot exceed Rust's privileges.** Native OS access requires going through Rust. Any JS driver that needs OS resources invokes Rust's fs commands, which dispatch through Rust's mount registry. A JS driver can only reach what Rust would let any caller reach.

### 7.3 Layer-side dispatch policy

Drivers do not declare which layers may use them. Each layer carries its own `LayerDispatchPolicy` — an explicit allowlist of driver kinds it will serve (§ 3.3). The matrix below describes the v1 policies, not driver self-restrictions:

| Driver kind | Layer 1 (OPFS stub) | Layer 2 (read tool) | Layer 3 (WASI) |
|---|---|---|---|
| `sandbox` | — | ✓ | ✓ |
| `bundled_resources` | — | ✓ | ✓ |
| `js:opfs` | ✓ | — | — |
| `js:memfs` | — | — | ✓ |

A "—" in this table means the layer's policy excludes that kind. The dispatcher returns a policy-denied error before reaching the driver. The driver itself remains unaware.

Two distinct error modes (per § 3.3):

- **Policy denied** (security-flavored message): `"path under mount '<prefix>' (kind <k>) is not accessible to the <layer-name> (denied by policy — see security spec § 7.4)"`. The layer's allowlist excludes the kind.
- **No compatible interface** (structural message): `"path under mount '<prefix>' (kind <k>) cannot be served by the <layer-name>: no <sync|async> interface registered"`. The layer's policy allows the kind but the driver hasn't registered the required interface.

The distinction matters for operators and reviewers — "we intentionally don't serve this" and "we couldn't serve this even if we wanted to" look the same to the caller otherwise.

### 7.4 LLM-mediated access to OPFS — why v1 denies

This is the most important security consideration in v1 and the reason layer 2 and layer 3 policies exclude `js:opfs`.

**What's in OPFS** (post-migration):

| Path | Contents | Sensitivity |
|---|---|---|
| `/home/user/.pi/agent/sessions/*.jsonl` | Full conversation history, all user prompts, all agent responses, all tool calls and results, all file contents the agent has previously read | **High** |
| `/home/user/.pi/settings/global.json` | Provider preferences, default model, UI settings | Modest |
| `/home/user/.pi/settings/project.json` | Project-scoped settings | Modest |
| `/home/user/.pi/models.json` | Cached models list (public) | Low |
| `/home/user/.pi/resources/extensions/*.js` | Extension bundle source code (in repo) | Low |
| `/home/user/.pi/extensions/.approvals.json` | Which tool calls have been user-approved | **Critical** (write) |

Credentials live in **Stronghold** (Rust-managed encrypted store under `app_data_dir`, not OPFS). Stronghold exfiltration is outside this design's attack surface.

**The read-side risk** is *prompt-injection-mediated session history exfiltration*. Session JSONL files contain everything the user has ever typed in PiDroid and everything the agent has ever returned, including the content of every file the agent has read or written. A malicious string in a file the agent later reads can drive the agent to read sessions and return them — at which point everything in the session is in the LLM provider's tokens, subject to provider logging, training, retention, and downstream use. Today this attack is impossible because no path from the agent's tool channel reaches OPFS. Granting agent OPFS read access opens it.

Cross-session mixing is a related concern: a user who runs sensitive work in one session and benign work in another expects them to be isolated. A read grant across all `sessions/*.jsonl` collapses that isolation through the LLM tool channel.

Settings exposure is modest — what providers you've connected, what model you prefer — but a sophisticated attacker who learns the user's preferred provider can craft a tailored phishing prompt.

Extension code and `models.json` are low-risk to expose (public information).

**The write-side risk** is dominated by `extensions/.approvals.json`:

- The approval ledger records which `write_extensions`, `write_settings`, etc. operations the user has approved. An agent that can write to it can forge approvals — the user clicks "Deny" → agent quietly writes "approved" → next call bypasses the gating UI entirely. This is a complete defeat of the approval system.
- Overwriting extension bundles in `/home/user/.pi/resources/extensions/*.js` is arbitrary code execution at next session start (or worker restart). Extensions run in the worker with full sync OPFS access, network access via `llmFetch`, and the ability to forge approvals via the ledger above.
- Session file corruption would damage history; less catastrophic than the above but still bad.

**Today's posture without this design.** Pi-coding-agent's internal code and extensions already have full sync OPFS access — code in the worker can read everything. What's new with agent OPFS access is that the **LLM-mediated tool channel** can drive reads and writes. That channel is uniquely susceptible to prompt injection in ways direct code is not.

**v1 policy.** Layer 2 and layer 3 dispatch policies exclude `js:opfs`. The agent and bash subshells cannot read or write any OPFS-backed file — the dispatcher returns the policy-denied error before reaching `OpfsDriver`. Pi-coding-agent's internal sync access (layer 1) is unchanged. This preserves today's effective security posture and lets us land the architecture cleanly.

**v1.5+ policy questions to decide before lifting the deny:**

1. **Default-deny per path, not default-allow.** Each subtree under `/home/user/.pi/` opts in to agent visibility; nothing is visible by default. This is the correct posture; the spec commits to it.
2. **Writes via the agent stay denied** until a use case justifies the risk and a specific scoped grant model exists. There is no foreseeable use case where the benefit outweighs the approval-ledger forgery risk.
3. **Per-subtree implementation.** Two viable approaches, both consistent with the "driver doesn't know about layers" rule:
   - Register sensitive subtrees as separate mounts. Example: `/home/user/.pi/agent/sessions` mounted with a dedicated `js:opfs-sessions` kind that no layer 2/3 policy allows; `/home/user/.pi/models.json` mounted with a different kind that layer 2's policy does allow. The deny is encoded entirely in layer policies — different mount kinds, different per-layer allowlists.
   - Layer 2/3 policies grow path-prefix-level rules (in addition to kind-level rules) — e.g., "allow `js:opfs` but only for prefixes matching `/home/user/.pi/models.json`." More expressive, but introduces a second policy dimension.

   The first option keeps `LayerDispatchPolicy` simple and pushes the granularity into mount-table design. v1.5's design is open.

### 7.5 JS driver review bar (documented)

The hybrid Rust/JS driver design intentionally allows JS-side drivers. They carry a higher review bar than Rust drivers:

- A Rust driver gets Rust's full security review and benefits from the Rust mount registry's enforcement.
- A JS driver runs in the worker, sandboxed by the WebView's runtime guarantees only. Any JS driver that exposes new capabilities (state machines, network reads, external storage) is a new surface to audit.
- New JS drivers require verifying: cannot leak state across processes (for stateful drivers like MemFS); cannot accept unsafe inputs; do not expose capabilities not declared in their `Capabilities`. When adding a JS driver, also review which layer policies (§ 3.3) should and shouldn't allow it — that decision lives in the layer code, not the driver.

This is added to [`docs/architecture/security.md`](../../architecture/security.md) by this work.

### 7.6 WASI / bash uses the same registry

Hostile WASM bytecode running in a bash subshell cannot reach mounts the rest of the system doesn't see, because WASI's dispatcher consults the same snapshot. There are no hidden WASI-only filesystem paths. `/work` ceases to exist; what was `/work/...` is now `/...` (the default sandbox mount), matching what every other layer sees.

### 7.7 Audit log

At boot, the mount registry logs the full table — every mount's prefix, driver kind, capabilities, `js_driver_id`, and the per-layer policy table — to console and emits a `mount_registry_initialized` diagnostic event the UI's `DiagnosticsView` surfaces. Operators see what's mounted without poking around.

**Split detail by audience.** The full payload is for operators (console + main-thread `DiagnosticsView`). The version visible to worker-side subscribers (which includes extensions, per [`src/agent/pi-rpc-server.ts`](../../../src/agent/pi-rpc-server.ts)) omits `js_driver_id`, leaving only `prefix`, `driver_kind` (which collapses every `js:*` entry to the literal string `"js"`), and `capabilities`. In v1 with only two JS drivers (one of which is denied entirely from layer 2/3) the disclosure risk is small; in v1.5 with potentially multiple OPFS sub-mounts each declaring its own sensitive subtree id, this becomes an attack roadmap for any extension. The split avoids handing extensions that map.

When v1.5 adds per-subtree OPFS mounts (§ 7.4), revisit whether even `driver_kind` and `prefix` should be redacted on the worker-visible event.

## 8. Migration plan

Five committable steps. Each leaves CI green.

**Step 0: PiDroid-chosen OPFS path migration.** Land the path moves (§ 5.3) and the one-shot migration (§ 5.4) before the registry exists. This is independently shippable: it just moves a few paths and adds a marker file. No interface changes. Tests cover the move + idempotence.

**Step 1: Build registry abstractions without consumers.** Introduce `MountRegistry`, `FsDriver` trait, `RelPath`, `Capabilities`, `FsError`, `LayerDispatchPolicy`, the Rust dispatcher, and the worker-side `JsDriverRegistry`, `JsFsDriver`, `JsFsDriverSync`, `FsCallContext`. New code has its own unit tests. No fs commands changed yet. CI green.

**Step 2: Convert `fs_bridge` to `SandboxDriver`.** Extract the current `validated_path` and per-command logic into a `SandboxDriver` impl. Rewrite the six `fs_*` Tauri commands as thin wrappers over `MountRegistry.dispatch(...)`. Register `/` → `SandboxDriver` at boot. Behavior byte-identical; existing tests stay green. This is the highest-risk step (touches security-critical code); gets careful review.

**Step 3: Migrate layer 1 (OPFS stub) to the dispatcher.** Extract OpfsDriver from `src/stubs/node-fs.ts`; rewrite `node-fs.ts` as the sync dispatcher (§ 5.5). Add snapshot fetch at worker boot. Register `/home/user/.pi` → `OpfsDriver`. Existing pi-coding-agent paths route via OpfsDriver and behave identically to today. Layer-1 callers for non-OPFS paths now throw the clear error.

**Step 4: Migrate WASI to the dispatcher.** Replace the hardcoded `/work` / `/tmp` dispatch in `wasi-fs-tauri.ts` with snapshot-driven dispatch. `/tmp` becomes `js:memfs`. `/work` goes away (paths under `/` are the sandbox mount). Existing WASI tests update to use `/` paths instead of `/work` (this is also more consistent with `VIRTUAL_CWD = "/"`).

**Step 5: Ship `/assets/pi-coding-agent`.** Extend `src-tauri/build.rs` to enumerate pi-coding-agent's docs/examples/README and emit the bundled-resources table; implement `BundledResourcesDriver`; register at `/assets/pi-coding-agent`; add the Vite alias override at `src/stubs/pi-coding-agent-config.ts` and wire it into `vite.config.ts`. End-to-end test: agent invokes `read("/assets/pi-coding-agent/docs/skills.md")` and gets content; agent prompt drives a "tell me about pi skills" interaction that produces an accurate answer. Verified on Android (where the existing `app.path().resource_dir()` approach would have failed silently).

After step 0 the PiDroid OPFS layout is final. After step 2 the registry is in production for layer 2. After step 3 layer 1 also dispatches via the registry. After step 4 layer 3 too. Step 5 is the user-visible deliverable.

## 9. Testing

Per the three-layer policy in [`docs/dev/test-infrastructure.md`](../../dev/test-infrastructure.md):

**Unit tests (vitest, node env):**

- `MountRegistry`: registration success and errors (bad prefix, duplicate prefix), freeze, longest-prefix-match correctness, child-mounts index, snapshot serialization shape
- Path normalization and `RelPath` construction: `..` rejection, `\0` rejection, double-slash collapse, trailing-slash stripping
- Dispatcher: per-layer policy enforcement, structural interface check, JS-only-mount refusal from Rust path, correct routing per driver kind
- `OpfsDriver`: all sync ops (round-trip the existing OPFS tests), shadow tree integrity, deferred-write buffer drain
- `MemFsDriver`: per-process state isolation across multiple `processId`s, missing-processId error, eviction on process exit, **dispatcher-owned processId** — no syscall or extended-syscall handler accepts a caller-supplied processId (test the WASI dispatcher rejects forged ids in the extended-syscall channel)
- `JsDriverRegistry`: registration, lookup, missing-impl boot failure for both sync and async interfaces
- Snapshot consumers: layer-1 stub throws PolicyDenied for non-`js:opfs` mounts with the expected message; layer-2 adapter dispatches JS vs Rust correctly; layer-3 dispatcher uses processId
- Layer dispatch policies: each layer's allowlist enforces the right deny on `js:opfs`; structural-vs-policy errors are distinguishable in fixtures
- Synthetic parent filtering: layer-2 `readdir`/`stat`/`exists` on `/home/user` do NOT reveal `.pi` (because `js:opfs` is excluded from layer-2 policy); layer-1 readdir on the same path DOES include `.pi`
- Audit log split: worker-visible `mount_registry_initialized` event omits `js_driver_id`; main-thread event includes it
- Migration: Web Locks serialize two concurrent migrations; second-comer sees marker and no-ops

**Rust unit tests (`cargo test`):**

- `MountRegistry` (the Rust source of truth)
- Each Rust driver: `SandboxDriver` (symlink defense intact), `BundledResourcesDriver` (read-only enforcement, sorted-slice lookup correctness, readdir on synthetic directories within the embedded table, build.rs-generated table is non-empty)
- Dispatcher rejection of JS-mount paths
- `validated_path` removal: existing `fs_bridge` tests adapted to assert via the new dispatcher path

**Playwright E2E:**

- Read tool reads `/assets/pi-coding-agent/docs/skills.md` and returns the expected content
- Read tool reading a non-existent path under `/assets/pi-coding-agent/` returns a clear NotFound error
- Read tool writing to `/assets/pi-coding-agent/foo.md` is rejected with a clear ReadOnly error
- Read tool reading `/home/user/.pi/anything` returns a clear PolicyDenied error pointing at the security spec
- `ls /assets` returns `["pi-coding-agent"]` (synthetic parent listing)
- Agent prompt-driven: simulate "tell me about pi skills" → agent reads `/assets/pi-coding-agent/docs/skills.md` and produces an accurate response

**Android emulator (`npm run test:android`):**

- `BundledResourcesDriver` resolves `/assets/pi-coding-agent/docs/skills.md` on Android (the build.rs-generated table is correctly compiled into the APK and accessible at runtime). This catches regressions where build.rs fails to enumerate or `include_bytes!` paths are wrong on the Android target.
- Bash subshell: `cat /assets/pi-coding-agent/docs/skills.md` works (WASI dispatch via registry)
- `/tmp` per-process isolation across two parallel bash invocations
- Layer 1 OPFS stub does not regress on Android: existing session JSONL writes work; settings persist; extension bundles load
- Migration runs to completion and is idempotent (re-launch sees marker, skips)
- `ls /home/user/.pi/agent/sessions/` via bash returns PolicyDenied (not silently empty)

**Bug-shape tests** (per [test-infrastructure.md § "Common bug shapes"](../../dev/test-infrastructure.md)):

- Wire-shape: `MountSnapshot` JSON shape stays compatible across Rust and TS (snapshot fixtures checked into the test suite)
- Persistence-cycle: registry is rebuilt identically across worker restarts (matters for the AgentService foreground-service restart path)
- Re-apply-path: the v1 snapshot is immutable; v1.5 runtime registration must invalidate snapshot-derived state. Spec out the contract now even though we don't implement runtime registration.

## 10. Out of scope (v1) and future work

**Out of scope, designed for:**

- **Runtime mount registration.** Adding requires: a Tauri event for snapshot invalidation; an authentication mechanism for "who may register"; a thread-safety story for the now-mutable registry; per-extension JS driver registration. The interface (`register`, `freeze`) accommodates this; the v1 `freeze()` step would become "freeze for boot, accept registrations under a lock thereafter."
- **Async OpfsDriver (v1.5).** Implements `JsFsDriver` async interface so layer 2/3 can read OPFS. Lands paired with the security policy decisions in § 7.4 (default-deny per path, writes denied, sensitive subtrees as separate mounts).
- **JSON-configured mounts.** Premature in v1; Rust code only.
- **Per-mount capability overrides.** Today a driver's capabilities are inherent to the driver impl. Mounting the same driver with different capabilities at different prefixes (e.g. sandbox r/o at `/backup`, r/w at `/`) is plausible; add when a use case emerges.
- **Overlay mounts.** Two drivers serving the same prefix (e.g. a writable shadow over a read-only base). Not modeled.
- **Bound mounts / symlinks across mount boundaries.** Not supported.
- **Dedicated mount management UI.** `DiagnosticsView` shows the audit log; no separate screen.

**Not designed for (intentional limits):**

- **Rust callers accessing JS-driver mounts.** No use case today; would require a bounce-back-to-worker mechanism. If a future need arises, design then. v1 returns a clear error.
- **Mounting drivers that need TLS / network at fs paths.** Possible with a future JS driver kind, but each such driver carries a significant security review; not contemplated for v1.

## 11. Open questions

- The audit log split (§ 7.7): is `driver_kind`-collapsed-to-`"js"` enough redaction for the worker-visible event, or should the prefix itself be redacted to opaque tokens for `js:*` mounts? v1 ships with full prefixes visible (a hostile extension already infers prefixes from PolicyDenied error messages anyway, per § 3.3). Revisit when v1.5 adds per-subtree OPFS mounts and the prefix set itself becomes sensitive.
- The migration in § 5.4 moves files atomically per-path but is not atomic across all paths. If a power loss happens between paths, the next boot's migration finds a mix of old/new. Resolution: the migration is idempotent per path (each path's move is "move if old exists; skip if old doesn't"). Marker is written only after all paths complete. Worth verifying this matches OPFS semantics for the implementing PR.
- The default driver for `/` is `SandboxDriver`. If a future product decision wants the agent's working directory to live elsewhere (e.g., per-project external storage), that's a config of the `SandboxDriver` constructor, not a change to the mount table. No spec impact.
