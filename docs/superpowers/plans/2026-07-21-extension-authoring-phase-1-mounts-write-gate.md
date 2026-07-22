# Extension Authoring Security — Phase 1: Mounts & Write-Gate — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split the single `/home/user/.pi` OPFS mount into per-category sub-prefix mounts, and give the agent's file tools (layer 2) read/write access to the extensions/resources mount — write-gated by an approval sheet — while conversation history and the approval ledger stay unreachable from layer 2.

**Architecture:** Rust registers additional JS sub-mounts under `/home/user/.pi` (longest-prefix-match gives them precedence over the base mount) and carries a per-mount `layer2` policy in the mount snapshot. The worker registers a sync + async `OpfsDriver` per JS mount. Layer-2 file ops route through the (previously unused) `LayerDispatcher`, which now consults each mount's `layer2` policy: deny read/write per category, and on approval-required writes to a JS mount, drive the existing Rust `ApprovalStore` via a new `approval_enforce` command wrapped in `withApproval`. Enforcement is worker-side because Rust never sees JS-mount traffic.

**Tech Stack:** Rust (Tauri 2.x, `MountRegistry`, `ApprovalStore`), TypeScript (worker realm, Vitest, Playwright, Android emulator suite).

## Enforcement boundary — read before trusting the write-gate

Phase 1's write-approval is a **guardrail on the honest tool path, NOT a boundary against a compromised worker.** Be precise about what it does and does not do, so nothing downstream over-trusts it:

- **Rust owns the grant *state*.** `ApprovalStore` (Rust process memory) is unforgeable: the only path to "granted" is the user tapping approve → `approval_grant` in Rust. A worker cannot mint a grant.
- **The worker owns the *check*.** `approval_enforce` is a command the worker *chooses* to call before an OPFS write. OPFS is a JS-only mount that Rust never sees (`fs_bridge` refuses those paths), so Rust cannot independently interpose. A fully compromised/injected worker can bypass the gate entirely by writing straight to OPFS via layer-1 `node-fs` or `navigator.storage`, never calling `approval_enforce`.
- **What Phase 1 therefore binds:** the *honest authoring path* — a prompt-injected agent using its `write` file tool trips the approval sheet, so the user can decline. That is the realistic attacker (spec §8), but it is a UX/guardrail, matching spec §7.2 / §10.1 ("wrapper enforcement is a guardrail in v1, not a boundary").
- **Where the Rust-enforced teeth live:** (1) the §4.1 fs-sandbox + egress allowlist cap blast radius no matter how a bundle is written; (2) **Phase 2's load-time hash-pin** verifies each bundle against the Rust-owned pinned ledger and refuses to load anything unpinned — the check a worker cannot forge. "Unapproved code cannot *run*" becomes true in Phase 2, not here.

Do not describe Phase 1's write-gate as "enforced by Rust" in code comments or commit messages. It is worker-side enforcement of a Rust-owned decision — accurate framing is "worker-side gate against the Rust-owned approval ledger."

## Global Constraints

- This is **Phase 1 of 4** for the spec `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` (§17.1). Phase 1 ends with the mount split + layer-2 write-gate working; the ledger **stays in OPFS** (Rust-owned pinning is Phase 2), capabilities are Phase 3, and `/reload` is Phase 4.
- **Security posture is deny-by-default at layer 2.** The base `/home/user/.pi` mount denies all layer-2 access; only explicitly-allowed sub-mounts (`resources`, `settings`, `models.json`) open up. `agent/sessions` and the `extensions` ledger dir stay denied. A test that proves a *denied* path throws is as load-bearing as one that proves an *allowed* path works.
- **Do not double-gate Rust mounts.** `sandbox` (`/`) and `bundled_resources` (`/assets/...`) keep enforcing approval in `fs_bridge.rs`; their `layer2` policy sets `requires_write_approval: false` so the worker-side gate does not fire a second sheet.
- **Android verification is MANDATORY** (CLAUDE.md): this touches `src/agent/**`, `src-tauri/src/**`. Unit + Playwright green is NOT sufficient. Task 12 runs `npm run test:android`.
- TS strict mode, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters` — unused imports/params break the build. No mid-function dynamic `import()` without a justifying comment.
- Never import `@earendil-works/pi-ai/compat`.
- Do not reorder `src/agent/worker.ts`'s leading imports (`process-shim`, `worker-tauri-proxy`, `llm-fetch`) — see AGENTS.md.
- Model identifier must not appear in any committed artifact.

---

## File Structure

**Rust (`src-tauri/src/`):**
- `mount/capabilities.rs` — MODIFY: add `MountPolicy` struct (layer-2 read/write/approval attributes).
- `mount/registry.rs` — MODIFY: `MountEntry` carries `policy: MountPolicy`; `register_js`/`register` gain policy-aware variants; default policy derived from `Capabilities` for back-compat.
- `mount/snapshot.rs` — MODIFY: `MountSnapshotEntry` serializes `policy`.
- `lib.rs` — MODIFY: register the category sub-mounts with explicit policies.
- `approval_policy.rs` — MODIFY: add `approval_enforce` Tauri command (calls `store.check`, returns `NeedsApproval:` on miss).
- `lib.rs` — MODIFY: register `approval_enforce` in the invoke handler.

**TypeScript (`src/agent/mount/`):**
- `types.ts` — MODIFY: `MountSnapshotEntry` gains `policy: MountPolicy`; add the `MountPolicy` interface.
- `layer-policy.ts` — MODIFY: add `layer2FromEntry(entry)` helper deciding read/write/approval from the mount entry.
- `layer-dispatcher.ts` — MODIFY: consult per-entry `layer2` policy on every op; inject an approval enforcer for JS-mount writes.

**TypeScript (`src/agent/fs-drivers/`):**
- `opfs-async.ts` — CREATE: `AsyncOpfsDriver implements JsFsDriver` — primes the sync handle then delegates to the sync `OpfsDriver`.
- `opfs.ts` — MODIFY: expose `absoluteParts(rel)` (public) so the async driver and callers can compute pool keys without reaching private state.

**TypeScript (`src/agent/`):**
- `execution-env-adapter.ts` — MODIFY: `ExecutionEnvAdapter` takes `{ dispatcher, ensureApproved }` deps and routes all ops through the dispatcher.
- `worker.ts` — MODIFY: register a sync + async `OpfsDriver` per JS mount; build the layer-2 `LayerDispatcher`; construct `ExecutionEnvAdapter` with deps.

**Tests:**
- `src-tauri/src/mount/registry.rs`, `capabilities.rs`, `snapshot.rs` — inline `#[cfg(test)]` additions.
- `src-tauri/src/approval_policy.rs` — inline test for `approval_enforce`.
- `tests/mount-layer2-policy.test.ts` — CREATE: per-category allow/deny/approval dispatch.
- `tests/opfs-async-driver.test.ts` — CREATE: async driver prime+delegate.
- `tests/execution-env-adapter-dispatch.test.ts` — CREATE: adapter routes through dispatcher, write-approval fires.
- `tests/android/extension-write-gate.spec.ts` — CREATE: real OPFS write to resources mount + approval round-trip; denied session read.

---

## Interfaces (locked for this phase)

```ts
// src/agent/mount/types.ts
export interface MountPolicy {
  layer2_read: boolean;
  layer2_write: boolean;
  requires_write_approval: boolean;
}
export interface MountSnapshotEntry {
  prefix: string;
  driver_kind: string;
  js_driver_id?: string;
  capabilities: Capabilities;
  policy: MountPolicy;   // NEW — always present after Phase 1
}
```

```rust
// src-tauri/src/mount/capabilities.rs
pub struct MountPolicy {
    pub layer2_read: bool,
    pub layer2_write: bool,
    pub requires_write_approval: bool,
}
impl MountPolicy {
    pub const DENY: Self = Self { layer2_read: false, layer2_write: false, requires_write_approval: false };
    pub const READ_ONLY: Self = Self { layer2_read: true, layer2_write: false, requires_write_approval: false };
    pub const READ_WRITE_APPROVAL: Self = Self { layer2_read: true, layer2_write: true, requires_write_approval: true };
    pub const READ_WRITE_NO_APPROVAL: Self = Self { layer2_read: true, layer2_write: true, requires_write_approval: false };
}
```

Approval scope reused: `{ action: "write_extensions", target: <absolute path> }` for resources, `{ action: "write_settings", target }` for settings. Both already have `describeAction` strings (`pi-rpc-server.ts:1579-1581`).

---

### Task 1: `MountPolicy` in Rust

**Files:**
- Modify: `src-tauri/src/mount/capabilities.rs`
- Modify: `src-tauri/src/mount/mod.rs` (re-export)
- Test: inline in `capabilities.rs`

**Interfaces:**
- Produces: `MountPolicy` struct + `DENY`/`READ_ONLY`/`READ_WRITE_APPROVAL`/`READ_WRITE_NO_APPROVAL` consts; `Serialize`/`Deserialize`/`Clone`/`Copy`.

- [ ] **Step 1: Write the failing test** — append to `capabilities.rs` `mod tests`:

```rust
    #[test]
    fn mount_policy_serializes_snake_case() {
        let json = serde_json::to_string(&MountPolicy::READ_WRITE_APPROVAL).unwrap();
        assert_eq!(json, r#"{"layer2_read":true,"layer2_write":true,"requires_write_approval":true}"#);
    }

    #[test]
    fn mount_policy_deny_blocks_everything() {
        let p = MountPolicy::DENY;
        assert!(!p.layer2_read && !p.layer2_write && !p.requires_write_approval);
    }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cd src-tauri && cargo test mount_policy`
Expected: FAIL — `MountPolicy` not found.

- [ ] **Step 3: Implement** — add to `capabilities.rs` above the `#[cfg(test)]`:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountPolicy {
    pub layer2_read: bool,
    pub layer2_write: bool,
    pub requires_write_approval: bool,
}

impl MountPolicy {
    pub const DENY: Self = Self { layer2_read: false, layer2_write: false, requires_write_approval: false };
    pub const READ_ONLY: Self = Self { layer2_read: true, layer2_write: false, requires_write_approval: false };
    pub const READ_WRITE_APPROVAL: Self = Self { layer2_read: true, layer2_write: true, requires_write_approval: true };
    pub const READ_WRITE_NO_APPROVAL: Self = Self { layer2_read: true, layer2_write: true, requires_write_approval: false };
}
```

In `mount/mod.rs`, change `pub use capabilities::Capabilities;` (line 14) to `pub use capabilities::{Capabilities, MountPolicy};`.

- [ ] **Step 4: Run to verify it passes**

Run: `cd src-tauri && cargo test mount_policy`
Expected: PASS (2 tests).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mount/capabilities.rs src-tauri/src/mount/mod.rs
git commit -m "Add MountPolicy struct for per-mount layer-2 attributes"
```

---

### Task 2: `MountEntry` carries a policy

**Files:**
- Modify: `src-tauri/src/mount/registry.rs`
- Test: inline in `registry.rs`

**Interfaces:**
- Consumes: `MountPolicy` (Task 1).
- Produces: `MountEntry.policy: MountPolicy`; `register_js_with_policy(prefix, driver_id, caps, policy)` and `register_with_policy(prefix, driver, policy)`; existing `register`/`register_js` keep working by deriving a default policy from capabilities (`writable → READ_WRITE_NO_APPROVAL`, else `READ_ONLY`).

- [ ] **Step 1: Write the failing test** — add to `registry.rs` `mod tests`:

```rust
    #[test]
    fn entry_carries_explicit_policy() {
        let mut r = MountRegistry::new();
        r.register_js_with_policy("/home/user/.pi/resources", "opfs-resources",
            Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL).unwrap();
        let frozen = r.freeze();
        let (e, _) = frozen.match_path("/home/user/.pi/resources/extensions/x.js").unwrap();
        assert!(e.policy.layer2_write && e.policy.requires_write_approval);
    }

    #[test]
    fn default_policy_derived_from_capabilities() {
        let mut r = MountRegistry::new();
        r.register_js("/ro", "x", Capabilities::READ_ONLY).unwrap();
        let frozen = r.freeze();
        let (e, _) = frozen.match_path("/ro/a").unwrap();
        assert!(e.policy.layer2_read && !e.policy.layer2_write);
    }
```

Add `MountPolicy` to the `use crate::mount::{...}` line in `registry.rs`.

- [ ] **Step 2: Run to verify it fails**

Run: `cd src-tauri && cargo test -p pidroid entry_carries_explicit_policy default_policy_derived`
Expected: FAIL — `register_js_with_policy` / `.policy` missing.

- [ ] **Step 3: Implement** — in `registry.rs`:

Add `pub policy: MountPolicy,` to `MountEntry`. Add:

```rust
    pub fn register_with_policy(&mut self, prefix: &str, driver: Arc<dyn FsDriver>, policy: MountPolicy) -> Result<(), String> {
        let caps = driver.capabilities();
        self.register_inner(prefix, DriverHandle::Rust(driver), caps, policy)
    }

    pub fn register_js_with_policy(&mut self, prefix: &str, driver_id: &str, capabilities: Capabilities, policy: MountPolicy) -> Result<(), String> {
        self.register_inner(prefix, DriverHandle::Js { driver_id: driver_id.to_string() }, capabilities, policy)
    }
```

Change `register`/`register_js` to call `register_inner(..., default_policy(caps))`. Change `register_inner` signature to take `policy: MountPolicy` and store it in the pushed `MountEntry`. Add:

```rust
fn default_policy(caps: Capabilities) -> MountPolicy {
    if caps.writable { MountPolicy::READ_WRITE_NO_APPROVAL } else { MountPolicy::READ_ONLY }
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `cd src-tauri && cargo test -p pidroid mount::registry`
Expected: PASS (all registry tests including the two new).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mount/registry.rs
git commit -m "MountEntry carries per-mount layer-2 policy"
```

---

### Task 3: Snapshot serializes the policy

**Files:**
- Modify: `src-tauri/src/mount/snapshot.rs`
- Test: inline in `snapshot.rs`

**Interfaces:**
- Consumes: `MountEntry.policy` (Task 2).
- Produces: `MountSnapshotEntry.policy` on the wire.

- [ ] **Step 1: Write the failing test** — in `snapshot.rs` `mod tests`, extend `snapshot_includes_all_entries_and_child_mounts` (or add a new test) to assert the emitted entry has a `policy` and register one mount with `register_js_with_policy(..., MountPolicy::DENY)`, then assert `snap.entries` contains an entry whose `policy.layer2_read == false`.

```rust
    #[test]
    fn snapshot_carries_policy() {
        let mut r = MountRegistry::new();
        r.register_js_with_policy("/home/user/.pi/agent/sessions", "opfs-sessions",
            Capabilities::READ_WRITE, MountPolicy::DENY).unwrap();
        let frozen: Arc<FrozenMountRegistry> = r.freeze();
        let snap = list_mounts_snapshot(&frozen); // helper below, or inline the map
        let e = snap.entries.iter().find(|e| e.prefix == "/home/user/.pi/agent/sessions").unwrap();
        assert!(!e.policy.layer2_read && !e.policy.layer2_write);
    }
```

If a `list_mounts_snapshot(&frozen)` helper does not exist, extract the mapping in `list_mounts` into a `pub(crate) fn build_snapshot(registry: &FrozenMountRegistry) -> MountSnapshot` and call it from both `list_mounts` and the test. Import `MountPolicy` in the test module.

- [ ] **Step 2: Run to verify it fails**

Run: `cd src-tauri && cargo test -p pidroid snapshot_carries_policy`
Expected: FAIL — `policy` field missing on `MountSnapshotEntry`.

- [ ] **Step 3: Implement** — add `pub policy: MountPolicy,` to `MountSnapshotEntry`; set `policy: e.policy` in the `.map(...)`. Extract `build_snapshot` if needed and import `MountPolicy`.

- [ ] **Step 4: Run to verify it passes**

Run: `cd src-tauri && cargo test -p pidroid mount::snapshot`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mount/snapshot.rs
git commit -m "Mount snapshot serializes per-mount policy"
```

---

### Task 4: Register category sub-mounts in `lib.rs`

**Files:**
- Modify: `src-tauri/src/lib.rs` (mount registration block, ~lines 136-155)
- Test: none new (covered by Rust registry tests + the TS/Android tests downstream). Verify with `cargo check`.

**Interfaces:**
- Consumes: `register_js_with_policy`, `MountPolicy` (Tasks 1-2).
- Produces: the runtime mount table with these JS mounts (base `opfs` unchanged so layer-1 `getOpfsDriver()` and existing sessions I/O keep working):

| prefix | driver_id | Capabilities | MountPolicy |
|---|---|---|---|
| `/home/user/.pi` | `opfs` | READ_WRITE | `DENY` |
| `/home/user/.pi/resources` | `opfs-resources` | READ_WRITE | `READ_WRITE_APPROVAL` |
| `/home/user/.pi/settings` | `opfs-settings` | READ_WRITE | `READ_WRITE_APPROVAL` |
| `/home/user/.pi/models.json` | `opfs-models` | READ_WRITE | `READ_ONLY` |
| `/home/user/.pi/agent/sessions` | `opfs-sessions` | READ_WRITE | `DENY` |
| `/home/user/.pi/extensions` | `opfs-ledger` | READ_WRITE | `DENY` |

- [ ] **Step 1: Implement** — replace the single `register_js("/home/user/.pi", "opfs", READ_WRITE)` call with the base mount **plus** the sub-mounts. Keep the base `register_js` (default policy would be `READ_WRITE_NO_APPROVAL`, which is wrong for the base), so use `register_js_with_policy` for the base too with `MountPolicy::DENY`:

```rust
            use crate::mount::MountPolicy;
            registry.register_js_with_policy("/home/user/.pi", "opfs",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::DENY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/resources", "opfs-resources",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/settings", "opfs-settings",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/models.json", "opfs-models",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::READ_ONLY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/agent/sessions", "opfs-sessions",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::DENY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/extensions", "opfs-ledger",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::DENY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
```

- [ ] **Step 2: Verify it compiles**

Run: `cd src-tauri && cargo check`
Expected: clean.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/lib.rs
git commit -m "Register per-category OPFS sub-mounts with layer-2 policies"
```

---

### Task 5: `approval_enforce` Rust command

**Files:**
- Modify: `src-tauri/src/approval_policy.rs`
- Modify: `src-tauri/src/lib.rs` (invoke_handler registration)
- Test: inline in `approval_policy.rs`

**Interfaces:**
- Produces: `#[tauri::command] approval_enforce(store, action: String, target: String) -> Result<(), String>` — `Ok(())` when a matching grant exists; `Err("NeedsApproval:{token}:{action}:{target}")` otherwise (identical shape to `fs_bridge::enforce_approval`, so the existing `parseNeedsApproval` + `withApproval` handle it unchanged).

- [ ] **Step 1: Write the failing test** — in `approval_policy.rs` `mod tests`:

```rust
    #[test]
    fn enforce_returns_needs_approval_then_ok_after_grant() {
        let store = ApprovalStore::new();
        let scope = ApprovalScope { action: "write_extensions".into(), target: "/home/user/.pi/resources/extensions/memory.js".into() };
        let err = store.check(&scope).unwrap_err();
        assert!(err.starts_with("NeedsApproval:"), "got {err}");
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&scope).is_ok());
    }
```

(This exercises the `check`/`grant` primitives the command wraps; the command itself is a thin Tauri wrapper. If an equivalent test already exists, skip and rely on it.)

- [ ] **Step 2: Run to verify it fails/passes** — Run `cd src-tauri && cargo test -p pidroid enforce_returns_needs_approval`. If `check`/`grant` already behave this way it PASSES immediately; that is fine — it locks the contract the command depends on.

- [ ] **Step 3: Implement the command** — add to `approval_policy.rs`:

```rust
#[tauri::command]
pub fn approval_enforce(
    store: tauri::State<ApprovalStore>,
    action: String,
    target: String,
) -> Result<(), String> {
    store.check(&ApprovalScope { action, target })
}
```

Register it in `lib.rs` `tauri::generate_handler![...]` alongside `approval_request`/`approval_grant`/`approval_revoke`.

- [ ] **Step 4: Verify**

Run: `cd src-tauri && cargo test -p pidroid && cargo check`
Expected: PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/approval_policy.rs src-tauri/src/lib.rs
git commit -m "Add approval_enforce command for worker-side JS-mount write gating"
```

---

### Task 6: `MountPolicy` on the TS snapshot type

**Files:**
- Modify: `src/agent/mount/types.ts`
- Test: none (type-only; consumed by Task 8/9 tests).

**Interfaces:**
- Produces: `MountPolicy` interface + `MountSnapshotEntry.policy`.

- [ ] **Step 1: Implement** — add to `types.ts`:

```ts
export interface MountPolicy {
  layer2_read: boolean;
  layer2_write: boolean;
  requires_write_approval: boolean;
}
```

Add `policy: MountPolicy;` to `MountSnapshotEntry`.

- [ ] **Step 2: Verify build**

Run: `npm run build`
Expected: type-checks (existing test fixtures that construct `MountSnapshotEntry` will now error for missing `policy` — that is expected; the next steps fix fixtures). If `tsc` flags test fixtures, note them for Task 8/9 where those fixtures are updated. If fixtures live in non-test source, fix them here to `policy: { layer2_read: true, layer2_write: true, requires_write_approval: false }` matching prior behavior.

- [ ] **Step 3: Commit**

```bash
git add src/agent/mount/types.ts
git commit -m "TS mount snapshot type carries per-mount policy"
```

---

### Task 7: `layer2FromEntry` policy helper

**Files:**
- Modify: `src/agent/mount/layer-policy.ts`
- Test: `tests/mount-layer2-policy.test.ts` (created here; extended in Task 9)

**Interfaces:**
- Consumes: `MountSnapshotEntry`, `MountPolicy` (Task 6).
- Produces: `interface Layer2Decision { read: boolean; write: boolean; requiresApproval: boolean }` and `export function layer2FromEntry(entry: MountSnapshotEntry): Layer2Decision`. For Rust mounts (`driver_kind !== "js"`) it returns `{ read: true, write: capabilities.writable, requiresApproval: false }` (Rust's `fs_bridge` owns approval). For JS mounts it returns the entry's `policy` fields mapped 1:1.

- [ ] **Step 1: Write the failing test** — create `tests/mount-layer2-policy.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { layer2FromEntry } from "../src/agent/mount/layer-policy";
import type { MountSnapshotEntry } from "../src/agent/mount/types";

function jsEntry(prefix: string, policy: MountSnapshotEntry["policy"]): MountSnapshotEntry {
  return { prefix, driver_kind: "js", js_driver_id: "opfs-x",
    capabilities: { readable: true, writable: true }, policy };
}

describe("layer2FromEntry", () => {
  it("maps a JS mount's policy 1:1", () => {
    const d = layer2FromEntry(jsEntry("/home/user/.pi/resources",
      { layer2_read: true, layer2_write: true, requires_write_approval: true }));
    expect(d).toEqual({ read: true, write: true, requiresApproval: true });
  });

  it("denies a DENY JS mount", () => {
    const d = layer2FromEntry(jsEntry("/home/user/.pi/agent/sessions",
      { layer2_read: false, layer2_write: false, requires_write_approval: false }));
    expect(d.read).toBe(false);
    expect(d.write).toBe(false);
  });

  it("lets Rust mounts through without worker-side approval", () => {
    const sandbox: MountSnapshotEntry = { prefix: "/", driver_kind: "sandbox",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } };
    const d = layer2FromEntry(sandbox);
    expect(d).toEqual({ read: true, write: true, requiresApproval: false });
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/mount-layer2-policy.test.ts`
Expected: FAIL — `layer2FromEntry` not exported.

- [ ] **Step 3: Implement** — add to `layer-policy.ts`:

```ts
import type { MountSnapshotEntry } from "./types";

export interface Layer2Decision {
  read: boolean;
  write: boolean;
  requiresApproval: boolean;
}

/**
 * Layer-2 (agent file-tool) decision for a mount. JS mounts carry an explicit
 * per-mount policy (Rust never sees their traffic, so the worker enforces it).
 * Rust mounts keep enforcing approval in fs_bridge.rs, so we never fire a
 * second worker-side sheet for them.
 */
export function layer2FromEntry(entry: MountSnapshotEntry): Layer2Decision {
  if (entry.driver_kind !== "js") {
    return { read: true, write: entry.capabilities.writable, requiresApproval: false };
  }
  return {
    read: entry.policy.layer2_read,
    write: entry.policy.layer2_write,
    requiresApproval: entry.policy.requires_write_approval,
  };
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/mount-layer2-policy.test.ts`
Expected: PASS (3 tests).

- [ ] **Step 5: Commit**

```bash
git add src/agent/mount/layer-policy.ts tests/mount-layer2-policy.test.ts
git commit -m "Add layer2FromEntry policy helper"
```

---

### Task 8: `AsyncOpfsDriver` (layer-2 JS dispatch target)

**Files:**
- Create: `src/agent/fs-drivers/opfs-async.ts`
- Modify: `src/agent/fs-drivers/opfs.ts` (add `absoluteParts` public method)
- Test: `tests/opfs-async-driver.test.ts`

**Interfaces:**
- Consumes: `OpfsDriver` (sync), `primeSyncHandle`.
- Produces: `class AsyncOpfsDriver implements JsFsDriver` — wraps a sync `OpfsDriver` for one mount; every method `await primeSyncHandle(absoluteParts)` (write/read/stat paths) then delegates to the sync method. `writeFile` primes then calls `writeFileSyncRaw`; `readFile` primes then `readFileSyncRaw` (returns `Uint8Array`); `mkdir` calls `mkdirSyncRaw({recursive:true})` (no prime needed); `exists`/`stat`/`readdir` delegate to sync (shadow-tree backed, no prime needed); `unlink` delegates.
- `OpfsDriver.absoluteParts(rel: string): string[]` returns `[...basePathParts, ...splitPath(rel)]`.

- [ ] **Step 1: Write the failing test** — create `tests/opfs-async-driver.test.ts`. Model it on the existing OPFS driver tests (search `tests/` for `OpfsDriver` usage and reuse the OPFS test harness/`initOPFSStub` mock). Minimum:

```ts
import { describe, it, expect, beforeEach } from "vitest";
import { OpfsDriver } from "../src/agent/fs-drivers/opfs";
import { AsyncOpfsDriver } from "../src/agent/fs-drivers/opfs-async";
// reuse the same OPFS shadow/state reset the other opfs tests use

describe("AsyncOpfsDriver", () => {
  it("writes then reads back through the sync driver", async () => {
    const sync = new OpfsDriver("/home/user/.pi/resources");
    const drv = new AsyncOpfsDriver("/home/user/.pi/resources", sync);
    await drv.writeFile("extensions/x.js", new TextEncoder().encode("hello"), {});
    const back = await drv.readFile("extensions/x.js", {});
    expect(new TextDecoder().decode(back)).toBe("hello");
    expect(await drv.exists("extensions/x.js", {})).toBe(true);
  });
});
```

Check how existing OPFS tests stub `primeSyncHandle`/OPFS in the Node env (they run in `tests/**/*.test.ts`, node env). If OPFS isn't available in node, the sync driver's deferred-write buffer path (`writeFileSyncRaw` with no handle → shadow + deferred) makes `readFileSyncRaw` reconstruct from the buffer — so the test works without a real OPFS handle. Confirm `primeSyncHandle` is a no-op-safe call in the node test env (it is: `opfs-fs-root` guards handle ops); if it throws, wrap the prime in the async driver in a `try/catch` that ignores "OPFS not available" exactly as `unlinkSyncRaw` does.

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/opfs-async-driver.test.ts`
Expected: FAIL — module not found.

- [ ] **Step 3: Implement** — add `absoluteParts` to `opfs.ts`:

```ts
  /** Absolute OPFS path-parts for `rel` (public: used by AsyncOpfsDriver + priming). */
  absoluteParts(rel: string): string[] {
    return this.pathParts(rel);
  }
```

Create `opfs-async.ts`:

```ts
// src/agent/fs-drivers/opfs-async.ts
//
// AsyncOpfsDriver — the layer-2 (async) face of an OPFS mount. Layer 2 (the
// agent's file tools) dispatches through LayerDispatcher, which needs an async
// JsFsDriver. This wraps the sync OpfsDriver: it primes the sync handle (so a
// brand-new file gets a real OPFS backing) and delegates to the sync methods.
import { primeSyncHandle } from "../opfs-fs-root";
import type { OpfsDriver } from "./opfs";
import type { JsFsDriver } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";

export class AsyncOpfsDriver implements JsFsDriver {
  readonly kind = "js:opfs";
  readonly capabilities: Capabilities;

  constructor(private readonly mountPrefix: string, private readonly sync: OpfsDriver) {
    this.capabilities = sync.capabilities;
  }

  private async prime(rel: string): Promise<void> {
    try {
      await primeSyncHandle(this.sync.absoluteParts(rel));
    } catch {
      // OPFS unavailable (node test env) — sync driver falls back to the
      // deferred-write/shadow path, mirroring unlinkSyncRaw's best-effort guard.
    }
  }

  async readFile(rel: string, _ctx: FsCallContext): Promise<Uint8Array> {
    await this.prime(rel);
    return this.sync.readFileSync(rel, {});
  }

  async writeFile(rel: string, content: Uint8Array, _ctx: FsCallContext): Promise<void> {
    await this.prime(rel);
    this.sync.writeFileSyncRaw(rel, content);
  }

  async exists(rel: string, _ctx: FsCallContext): Promise<boolean> {
    return this.sync.existsSync(rel, {});
  }

  async stat(rel: string, _ctx: FsCallContext): Promise<FileStats> {
    return this.sync.statSync(rel, {});
  }

  async readdir(rel: string, _ctx: FsCallContext): Promise<DirEntry[]> {
    return this.sync.readdirSync(rel, {});
  }

  async mkdir(rel: string, _ctx: FsCallContext): Promise<void> {
    this.sync.mkdirSyncRaw(rel, { recursive: true });
  }

  async unlink(rel: string, _ctx: FsCallContext): Promise<void> {
    this.sync.unlinkSyncRaw(rel);
  }
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/opfs-async-driver.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/fs-drivers/opfs-async.ts src/agent/fs-drivers/opfs.ts tests/opfs-async-driver.test.ts
git commit -m "Add AsyncOpfsDriver: layer-2 async face of an OPFS mount"
```

---

### Task 9: `LayerDispatcher` enforces per-mount layer-2 policy + write-approval

**Files:**
- Modify: `src/agent/mount/layer-dispatcher.ts`
- Test: extend `tests/mount-layer2-policy.test.ts`

**Interfaces:**
- Consumes: `layer2FromEntry` (Task 7), `AsyncOpfsDriver` via the registry's `getAsync` (Task 8/11), `MountSnapshotEntry.policy`.
- Produces: `LayerDispatcher` constructor gains an `ensureApproved: (action: string, target: string) => Promise<void>` callback (the withApproval-wrapped `approval_enforce` caller). Read ops throw `"path ... denied by layer-2 policy (read)"` when `!decision.read`; write ops throw the write variant when `!decision.write`; when `decision.requiresApproval`, `await ensureApproved(scopeForPrefix(entry.prefix), path)` runs before dispatch. `scopeForPrefix` maps `resources` → `write_extensions`, `settings` → `write_settings`; default `write_extensions`.
- The old `checkPolicy(kind, prefix)` (kind-allowlist) is **replaced** by the per-entry decision for layer-2 use; keep the old constructor `policy: LayerDispatchPolicy` param for layer-1/other callers OR make the policy optional. Since only tests construct `LayerDispatcher` today, switch it to the new model: constructor `(snapshot, jsDrivers, invokeFn, ensureApproved)`.

- [ ] **Step 1: Write the failing tests** — append to `tests/mount-layer2-policy.test.ts`. Build a `LayerDispatcher` over a hand-built snapshot with resources (approval) + sessions (deny) mounts and a fake async driver + fake `invokeFn`; assert:
  - read of a sessions path throws "denied".
  - write of a resources path calls `ensureApproved("write_extensions", path)` exactly once, then dispatches to the JS driver.
  - write of a resources path when `ensureApproved` resolves succeeds; when it rejects, the write does not reach the driver.

```ts
import { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
// fake async driver implementing JsFsDriver recording writes; fake invokeFn
```

(Write the full fakes inline — a `JsFsDriver` stub whose `writeFile` pushes to an array, an `ensureApproved` spy, a snapshot with entries sorted longest-prefix-first including `/home/user/.pi/resources` and `/home/user/.pi/agent/sessions`.)

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/mount-layer2-policy.test.ts`
Expected: FAIL — new constructor signature / behavior absent.

- [ ] **Step 3: Implement** — rewrite `layer-dispatcher.ts`'s constructor and `checkPolicy`:

```ts
import { layer2FromEntry } from "./layer-policy";

export class LayerDispatcher {
  constructor(
    private snapshot: MountSnapshot,
    private jsDrivers: JsDriverRegistry,
    private invokeFn: typeof TauriInvoke,
    private ensureApproved: (action: string, target: string) => Promise<void>,
  ) {}

  private decide(path: string) {
    const { entry, rel } = matchMount(path, this.snapshot);
    return { entry, rel, decision: layer2FromEntry(entry) };
  }

  private denyRead(prefix: string): never {
    throw new Error(`path under mount '${prefix}' is not readable by the agent file tools (denied by layer-2 policy)`);
  }
  private denyWrite(prefix: string): never {
    throw new Error(`path under mount '${prefix}' is not writable by the agent file tools (denied by layer-2 policy)`);
  }
```

Update each op. Reads (`readFile`/`exists`/`stat`/`readdir`): `const { entry, rel, decision } = this.decide(path); if (!decision.read) this.denyRead(entry.prefix);` then existing dispatch (JS via `getAsync`, else `invokeFn`). Writes (`writeFile`/`mkdir`):

```ts
  async writeFile(path: string, content: Uint8Array): Promise<void> {
    const { entry, rel, decision } = this.decide(path);
    if (!decision.write) this.denyWrite(entry.prefix);
    if (decision.requiresApproval) {
      await this.ensureApproved(scopeForPrefix(entry.prefix), path);
    }
    if (entry.driver_kind === "js") {
      const drv = this.requireAsyncDriver(entry.js_driver_id!, `js:${entry.js_driver_id}`, entry.prefix);
      return drv.writeFile(rel, content, {});
    }
    await this.invokeFn("fs_write_bytes", wrapBinaryInvokeBody(encodeBinaryEnvelope({ path }, content)));
  }
```

Add:

```ts
function scopeForPrefix(prefix: string): string {
  if (prefix.startsWith("/home/user/.pi/settings")) return "write_settings";
  return "write_extensions";
}
```

Remove the now-unused `LayerDispatchPolicy` import and the `policy`/`layerName` references. Keep `requireAsyncDriver`.

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/mount-layer2-policy.test.ts tests/layer-dispatcher.test.ts`
Expected: PASS. If `tests/layer-dispatcher.test.ts` constructs the old signature, update it to the new constructor (it is the only other caller).

- [ ] **Step 5: Commit**

```bash
git add src/agent/mount/layer-dispatcher.ts tests/mount-layer2-policy.test.ts tests/layer-dispatcher.test.ts
git commit -m "LayerDispatcher enforces per-mount layer-2 policy and write-approval"
```

---

### Task 10: `ExecutionEnvAdapter` routes through the dispatcher

**Files:**
- Modify: `src/agent/execution-env-adapter.ts`
- Test: `tests/execution-env-adapter-dispatch.test.ts`

**Interfaces:**
- Consumes: `LayerDispatcher` (Task 9).
- Produces: `ExecutionEnvAdapter` constructor `constructor(private readonly dispatcher: LayerDispatcher)`. All ops delegate to the dispatcher instead of calling `invoke` directly:
  - `readOps.readFile` → `Buffer.from(await dispatcher.readFile(p))`; `.access` → `if (!(await dispatcher.exists(p))) throw ENOENT`.
  - `editOps.readFile`/`writeFile`/`access` similarly (`writeFile` → `dispatcher.writeFile(p, encode(content))`).
  - `writeOps.writeFile` → `dispatcher.writeFile`; `.mkdir` → `dispatcher.mkdir`.
  - `grepOps.isDirectory` → `(await dispatcher.stat(p)).is_dir`; `.readFile` → decode `dispatcher.readFile`.
  - `lsOps.exists` → `dispatcher.exists`; `.stat` → `{ isDirectory: () => (await dispatcher.stat(p)).is_dir }`; `.readdir` → `(await dispatcher.readdir(p)).map(e => e.name)`.
  - `findOps.exists` → `dispatcher.exists`; `.glob` → keep `walkFsTree` but pass an `invokeFn` that reads dirs via the dispatcher: `walkFsTree(dispatcherReaddirShim, ...)`. Simplest: give `walkFsTree` a small adapter closure `(cmd, {path}) => dispatcher.readdir(path)` typed to its existing `invokeFn` shape, OR keep `findOps.glob` on `invoke` (glob only reads dir names via `fs_readdir`, which for sandbox paths still works). **Decision:** keep `findOps.glob` on `invoke` for this phase (glob is read-only over the sandbox `/` mount, unaffected by the OPFS split) to avoid reshaping `walkFsTree`; add a code comment noting it. This keeps the change surface minimal and correct.

- [ ] **Step 1: Write the failing test** — create `tests/execution-env-adapter-dispatch.test.ts`: construct a fake `LayerDispatcher` (object with `readFile`/`writeFile`/`exists`/`stat`/`readdir`/`mkdir` spies), build `new ExecutionEnvAdapter(fakeDispatcher as any)`, and assert `writeOps.writeFile("/home/user/.pi/resources/extensions/x.js", "code")` calls `dispatcher.writeFile` with the right path + encoded bytes, and `readOps.readFile` decodes what the dispatcher returns.

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/execution-env-adapter-dispatch.test.ts`
Expected: FAIL — constructor takes no args / still calls invoke.

- [ ] **Step 3: Implement** — rewrite the six ops to delegate to `this.dispatcher`. Keep `VIRTUAL_CWD`, `isFsNotFoundError`, `walkFsTree` exports unchanged. Remove now-unused `invoke`/envelope imports if `findOps.glob` is the only remaining `invoke` caller (keep `invoke` import for glob). Example:

```ts
export class ExecutionEnvAdapter {
  constructor(private readonly dispatcher: LayerDispatcher) {}

  readonly readOps: ReadOperations = {
    readFile: async (p) => Buffer.from(await this.dispatcher.readFile(tauriPath(p))),
    access: async (p) => {
      if (!(await this.dispatcher.exists(tauriPath(p)))) {
        throw new Error(`ENOENT: no such file or directory: ${p}`);
      }
    },
  };
  // ...editOps, writeOps, grepOps, lsOps as specified above...
  readonly findOps: FindOperations = {
    exists: (p) => this.dispatcher.exists(tauriPath(p)),
    // glob stays on invoke: read-only fs_readdir over the sandbox mount,
    // unaffected by the OPFS mount split. See Phase-1 plan Task 10.
    glob: (pattern, cwd, options) =>
      walkFsTree(invoke, { cwd, pattern, limit: options.limit, ignore: options.ignore }),
  };
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/execution-env-adapter-dispatch.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/execution-env-adapter.ts tests/execution-env-adapter-dispatch.test.ts
git commit -m "Route ExecutionEnvAdapter through LayerDispatcher"
```

---

### Task 11: Wire the worker boot (register per-mount drivers + build dispatcher)

**Files:**
- Modify: `src/agent/worker.ts` (mount setup ~185-205; adapter construction ~269)
- Test: none new (integration verified by Playwright Task via boot + Android Task 12). Verify boot doesn't regress with the full unit suite.

**Interfaces:**
- Consumes: everything above.
- Produces: for every JS mount entry in the snapshot, `jsDrivers.registerSync(id, new OpfsDriver(prefix))` **and** `jsDrivers.registerAsync(id, new AsyncOpfsDriver(prefix, syncDriver))`. The base `opfs` driver stays registered (layer-1 `getOpfsDriver()` depends on the literal id). A `LayerDispatcher` is built with `ensureApproved` = a `withApproval`-wrapped `invoke("approval_enforce", {action, target})`. `ExecutionEnvAdapter` is constructed with that dispatcher.

- [ ] **Step 1: Implement the driver registration** — replace lines ~194-205:

```ts
  const jsMountEntries = mountSnapshot.entries.filter(
    (e) => e.driver_kind === "js" && e.js_driver_id,
  );
  const baseOpfs = jsMountEntries.find((e) => e.js_driver_id === "opfs");
  if (!baseOpfs) {
    throw new Error(
      "mount snapshot missing js:opfs base entry — Rust setup must register /home/user/.pi (id 'opfs')",
    );
  }
  const jsDrivers = new JsDriverRegistry();
  for (const e of jsMountEntries) {
    const sync = new OpfsDriver(e.prefix);
    jsDrivers.registerSync(e.js_driver_id!, sync);
    jsDrivers.registerAsync(e.js_driver_id!, new AsyncOpfsDriver(e.prefix, sync));
  }
  jsDrivers.freeze();
  setJsDriverRegistry(jsDrivers);
```

Add the import: `import { AsyncOpfsDriver } from "./fs-drivers/opfs-async";`.

- [ ] **Step 2: Build the dispatcher + adapter** — at the `const adapter = new ExecutionEnvAdapter();` site (~269), replace with:

```ts
  const ensureApproved = (action: string, target: string): Promise<void> =>
    withApproval(
      async () => { await invoke("approval_enforce", { action, target }); },
      (method, params) => server!.requestUI(method, params),
    );
  const layer2Dispatcher = new LayerDispatcher(mountSnapshot, jsDrivers, invoke, ensureApproved);
  const adapter = new ExecutionEnvAdapter(layer2Dispatcher);
```

Add imports for `LayerDispatcher` and `withApproval` (from `./pi-rpc-server` — confirm it is exported; it is, per `pi-rpc-server.ts:1556`). Confirm `server` is in scope at this point (it is used the same lazy way by `netHostApi` just below). If `withApproval`'s `requestUI` generic type needs the explicit `<{ token; lifetime }>`, mirror the `netHostApi` call site exactly.

- [ ] **Step 3: Verify the whole unit suite + build**

Run: `npm run build && npm test`
Expected: type-checks clean; all unit tests green. Fix any fixture that constructs `MountSnapshotEntry` without `policy` or `ExecutionEnvAdapter` without a dispatcher.

- [ ] **Step 4: Commit**

```bash
git add src/agent/worker.ts
git commit -m "Wire per-mount OPFS drivers + layer-2 dispatcher into worker boot"
```

---

### Task 12: Playwright E2E — deny/allow at layer 2

**Files:**
- Create/Modify: `tests/e2e/extension-write-gate.spec.ts`
- Test seam: uses `PIDROID_TEST_SEAM=1` `window.__pidroidTest` helpers if a file-write helper exists; otherwise drive via the agent read/write tools through the mocked LLM.

**Interfaces:**
- Consumes: the running app with the Phase-1 mount split.

- [ ] **Step 1: Write the spec** — assert (a) a layer-2 write to `/home/user/.pi/resources/extensions/probe.js` triggers the approval sheet and, once approved, the file reads back; (b) a layer-2 read of a `/home/user/.pi/agent/sessions/*.jsonl` path is denied (error surfaced, no content). Reuse the Tauri IPC mock (`tests/e2e/fixtures/tauri-mock.ts`) — ensure the mock's `approval_enforce` command mirrors the Rust store (grant-after-request). If the mock lacks an approval store, extend it minimally to return `NeedsApproval:` then succeed after `approval_grant`.

- [ ] **Step 2: Run**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npm run test:e2e -- extension-write-gate` (adjust `chromium-<n>`; see AGENTS.md).
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/extension-write-gate.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "E2E: layer-2 write-gate allow (resources) + deny (sessions)"
```

---

### Task 13: Android emulator verification (MANDATORY)

**Files:**
- Create: `tests/android/extension-write-gate.spec.ts`

**Interfaces:**
- Consumes: the real Android WebView + real Tauri IPC + real OPFS + real `ApprovalStore`.

- [ ] **Step 1: Ensure an emulator is running**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
If empty: `emulator -list-avds` then `emulator -avd <name> -no-snapshot-load &` then `adb wait-for-device`. If genuinely unavailable, REPORT BLOCKED — do not skip.

- [ ] **Step 2: Write the spec** — real OPFS write to `/home/user/.pi/resources/extensions/probe.js` via the agent write tool (mock LLM), approval round-trip over real IPC (`approval_enforce` → sheet → `approval_grant`), read-back; and a denied read of an `agent/sessions` path. Model on the existing `tests/android/*.spec.ts` structure (device lifecycle, boot marker).

- [ ] **Step 3: Run the targeted spec**

Run: `npm run test:android -- extension-write-gate` (or the suite's single-spec invocation; fall back to full `npm run test:android`).
Expected: PASS. If red, debug against the real WebView (CSP, IPC, OPFS priming) — a green unit suite with a red Android suite has happened before (AGENTS.md). 3-cycle limit on iteration, but run at least once.

- [ ] **Step 4: Commit**

```bash
git add tests/android/extension-write-gate.spec.ts
git commit -m "Android: real OPFS layer-2 write-gate + denied session read"
```

---

### Task 14: Docs + final verification

**Files:**
- Modify: `docs/architecture/security.md` (note the per-category mount policy replacing the blanket `js:opfs` deny)
- Modify: `docs/superpowers/audit/2026-05-21-implementation-vs-plans.md` if it tracks the mount deny (optional — only if the file references the exclusion)

- [ ] **Step 1:** Update `docs/architecture/security.md`: replace the description of the blanket layer-2/3 `js:opfs` exclusion with the per-mount policy (resources = read + write-with-approval; sessions/ledger = deny; settings = read + write-with-approval; models.json = read-only). Reference the spec §5-6 and §17.

- [ ] **Step 2: Full verification pass**

Run: `npm run build && npm test && cd src-tauri && cargo test && cargo check`
Expected: all green. Record the actual output — do not claim green without it (verification-before-completion).

- [ ] **Step 3: Commit + push**

```bash
git add docs/architecture/security.md
git commit -m "Document per-category mount policy (Phase 1)"
git push -u origin claude/extension-authoring-security-l2rqy4
```

---

## Self-Review notes

- **Spec coverage (Phase-1 slice of §14):** split `/home/user/.pi` into per-category mounts (Tasks 1-4, 11) ✓; per-mount policies with write-approval (Tasks 1-3, 7, 9) ✓; permit agent file tools on the extensions mount (Tasks 8-11) ✓. Ledger-to-Rust (§8), capabilities (§7), `/reload` (§11), provenance (§9) are **out of scope** — Phases 2-4.
- **Deny paths tested:** sessions + ledger denial asserted at unit (Task 9), E2E (Task 12), and Android (Task 13) — the security posture, not just the happy path.
- **No double-gate:** `layer2FromEntry` returns `requiresApproval: false` for Rust mounts (Task 7), so sandbox writes keep their single `fs_bridge` gate.
- **Layer-1 preserved:** base `opfs` mount + per-id sync driver registration (Task 11) keep pi's session I/O and `getOpfsDriver()` working; `agent/sessions` is a JS mount with a registered sync driver, so layer-1 writes still resolve.
- **Type consistency:** `MountPolicy` fields are snake_case on both wires (Rust serde default + TS interface); `layer2FromEntry` returns camelCase `Layer2Decision`; `ensureApproved(action, target)` signature matches Task 5's command params and Task 9's call site.
