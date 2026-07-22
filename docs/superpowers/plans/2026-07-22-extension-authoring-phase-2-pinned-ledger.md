# Extension Authoring Security — Phase 2: Rust-owned Pinned Ledger + Hash-Pinning — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make "unapproved code cannot run" Rust-enforced: move the extension approval ledger out of OPFS into a **persistent, Rust-owned pin store**, record a `(content-hash, capabilities)` pin when the agent's write-approval is granted, and have the extension loader **refuse to load any bundle that is unpinned or whose bytes don't match its pin**.

**Architecture:** A new Rust module `extension_pins.rs` owns a persistent JSON ledger at `{app_data_dir}/.extension-pins.json` (sibling to `.vault-salt`, outside the agent-reachable `workspace/` sandbox). Two Tauri commands: `pin_extension(name, hash, capabilities)` (records/overwrites a pin) and `check_extension_pin(name, hash)` (returns approved + capabilities). The Phase-1 layer-2 write-gate, after the user approves an extension-bundle write, computes `sha256(content)` and records the pin. `OPFSResourceLoader`'s user-bundle branch computes `sha256(source)` at load and refuses on mismatch/absence. The dead OPFS `.approvals.json` ledger is retired.

**Tech Stack:** Rust (Tauri 2.x managed state, serde_json, `std::fs`), TypeScript (worker realm, Web Crypto SHA-256, Vitest, Playwright, Android emulator suite).

## Enforcement boundary — what changes vs Phase 1

Phase 1's write-gate is a worker-side guardrail (a compromised worker can write straight to OPFS, bypassing the gate). **Phase 2 adds the Rust-enforced teeth:** the pin *state* is Rust-owned and persistent, so a worker cannot forge a pin. Even a bundle written by bypassing the layer-2 gate (direct OPFS/layer-1 write) will **not load**, because no matching pin exists. The honest loader checks the Rust ledger; the realistic attacker (a prompt-injected agent using its write tools) cannot mint the Rust-side pin. A *fully* compromised worker could still skip the loader's check — that residual is closed only by v2 isolation (spec §10.3), out of scope here.

## Global Constraints

- This is **Phase 2 of 4** (spec `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md`, §8, §14, §17.6, §18). Phase 2 = pinned ledger + hash-verify. Capability *manifest parsing/enforcement* is Phase 3 — Phase 2 pins `capabilities: []` (the field exists; Phase 3 populates it). `/reload` is Phase 4.
- **Fail-closed.** Unpinned or hash-mismatched bundles are REFUSED (skipped with a per-bundle diagnostic), never loaded. Pre-existing user bundles with no pin must be re-approved. A test proving refusal is as load-bearing as one proving load.
- **The pin store must be PERSISTENT** (survives app restart). An in-memory store would refuse every bundle after each restart. This is the worker-restart / persistence-cycle bug shape — it needs an explicit "pin survives store reload" test.
- **The ledger lives OUTSIDE the sandbox** (`{app_data_dir}/.extension-pins.json`, NOT under `workspace/`), so the agent's fs tools cannot reach it — mirroring `.vault-salt` (`fs_bridge.rs:88-91`).
- **Hash domain must match.** The write-time hash and the load-time hash must both be `SHA-256` over the **exact UTF-8 bytes of the `.js` bundle** (the string `readFileSync(extensionPath, {encoding:"utf-8"})` returns, and the string the write tool wrote). Do not hash TS `?raw` source (the old ledger's mistake).
- **`#67` priming contract (spec §18).** The loader already primes each bundle handle before `readFileSync` — insert the hash-verify **after that primed read**; do NOT add a second read. Use the exported `pathParts` from `opfs-paths.ts`. Any new OPFS sync read must be primed or it trips `OPFS_NOT_PRIMED_MARKER` (tests assert its absence).
- **Android verification is MANDATORY** (touches `src/agent/**`, `src-tauri/src/**`). Task 9 authors + (if an emulator is available) runs the Android spec; if no emulator, REPORT BLOCKED — do not silently skip.
- TS strict, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`. No unjustified mid-function dynamic `import()`. Never import `@earendil-works/pi-ai/compat`. Do not reorder worker.ts's leading imports. Model identifier must not appear in any committed artifact.

---

## File Structure

**Rust (`src-tauri/src/`):**
- `extension_pins.rs` — CREATE: `ExtensionPin`, `ExtensionPinStore` (persistent JSON: `load`/`pin`/`check`), Tauri commands `pin_extension` + `check_extension_pin`.
- `lib.rs` — MODIFY: `mod extension_pins;`; construct `ExtensionPinStore` in `.setup()` from `app.path().app_data_dir()`, `app.manage()` it; register the two commands.

**TypeScript (`src/agent/`):**
- `extension-hash.ts` — CREATE: `sha256Hex` (moved out of `system-approvals.ts`, the one shared hashing util).
- `opfs-resource-loader.ts` — MODIFY: user-bundle branch verifies the hash against `check_extension_pin` before eval; refuse on mismatch/unpinned. Constructor takes an injected `checkPin` fn (testable).
- `mount/layer-dispatcher.ts` — MODIFY: `writeFile` records a pin for approved extension-bundle writes via an injected `recordExtensionPin` callback.
- `worker.ts` — MODIFY: wire `recordExtensionPin`/`checkPin` to `invoke("pin_extension"|"check_extension_pin", …)`; remove the `writeSystemApprovals` / OPFS `.approvals.json` boot write.
- `system-approvals.ts` — DELETE (dead after retiring the OPFS ledger); `sha256Hex` moves to `extension-hash.ts`.

**Tests:**
- `src-tauri/src/extension_pins.rs` — inline `#[cfg(test)]`: pin→check match/mismatch/unpinned; persistence round-trip (write file, reload store, pin still present); capabilities carried.
- `tests/extension-pin-verify.test.ts` — loader refuses unpinned + mismatched, loads matched (fake `checkPin`).
- `tests/extension-pin-record.test.ts` — dispatcher records a pin on approved extension-bundle write; not on settings write; not on Rust mount.
- `tests/e2e/extension-pin.spec.ts` — write+approve → load; tamper → refuse; unpinned → refuse.
- `tests/android/extension-pin.spec.ts` — real IPC pin round-trip, hash-mismatch refusal, persistence across worker restart.

---

## Interfaces (locked for this phase)

```rust
// src-tauri/src/extension_pins.rs
#[derive(Clone, Serialize, Deserialize)]
pub struct ExtensionPin {
    pub hash: String,               // lowercase hex SHA-256 of the .js bundle bytes
    pub capabilities: Vec<String>,  // [] in Phase 2; Phase 3 populates from the manifest
    pub approved_at_ms: i64,
}
#[derive(Serialize)]
pub struct PinCheckResult { pub approved: bool, pub capabilities: Vec<String> }

pub struct ExtensionPinStore { /* Mutex<HashMap<String, ExtensionPin>> + PathBuf */ }
impl ExtensionPinStore {
    pub fn load(path: PathBuf) -> Self;                                  // reads JSON if present, else empty
    pub fn pin(&self, name: &str, hash: String, capabilities: Vec<String>, approved_at_ms: i64) -> Result<(), String>; // upsert + persist
    pub fn check(&self, name: &str, hash: &str) -> PinCheckResult;      // approved = pin exists AND hash matches
}
// #[tauri::command] pin_extension(store, name, hash, capabilities, approved_at_ms) -> Result<(), String>
// #[tauri::command] check_extension_pin(store, name, hash) -> PinCheckResult
```

```ts
// src/agent/extension-hash.ts
export async function sha256Hex(content: string): Promise<string>;

// worker-injected callbacks
type CheckPin = (name: string, hash: string) => Promise<{ approved: boolean; capabilities: string[] }>;
type RecordExtensionPin = (name: string, hash: string, capabilities: string[]) => Promise<void>;
```

Ledger JSON on disk: `{ "version": 1, "pins": { "<name>": { "hash": "...", "capabilities": [], "approvedAt": 0 } } }`.

---

### Task 1: `ExtensionPin` + persistent `ExtensionPinStore` (Rust)

**Files:**
- Create: `src-tauri/src/extension_pins.rs`
- Modify: `src-tauri/src/lib.rs` (add `mod extension_pins;` near the other `mod` declarations)
- Test: inline `#[cfg(test)]` in `extension_pins.rs`

**Interfaces:**
- Produces: `ExtensionPin`, `PinCheckResult`, `ExtensionPinStore::{load, pin, check}` per the locked interfaces. Persistence: `pin()` writes the whole map to the JSON file (pretty). `load()` reads it if present (else empty map); a parse error logs and starts empty (never panics). File written with `0600` perms on unix (mirror `ensure_vault_salt_path` in `lib.rs:44-49`).

- [ ] **Step 1: Write the failing tests** — in `extension_pins.rs` `#[cfg(test)]`, using `std::env::temp_dir()` + a unique subdir per test (no `Date`/`rand` in the store itself; tests pass a fixed `approved_at_ms`):

```rust
    #[test]
    fn pin_then_check_matches_and_mismatches() {
        let dir = std::env::temp_dir().join("pidroid-pin-test-1");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = ExtensionPinStore::load(dir.join(".extension-pins.json"));
        store.pin("memory", "abc123".into(), vec![], 100).unwrap();
        assert!(store.check("memory", "abc123").approved);
        assert!(!store.check("memory", "DIFFERENT").approved); // tampered
        assert!(!store.check("unknown", "abc123").approved);    // unpinned
    }

    #[test]
    fn pin_persists_across_reload() {
        let dir = std::env::temp_dir().join("pidroid-pin-test-2");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".extension-pins.json");
        { let s = ExtensionPinStore::load(path.clone()); s.pin("memory", "h".into(), vec!["network".into()], 7).unwrap(); }
        let reloaded = ExtensionPinStore::load(path);          // simulates app restart
        let r = reloaded.check("memory", "h");
        assert!(r.approved);
        assert_eq!(r.capabilities, vec!["network".to_string()]); // capabilities survive
    }

    #[test]
    fn pin_upsert_replaces_prior_version() {
        let dir = std::env::temp_dir().join("pidroid-pin-test-3");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = ExtensionPinStore::load(dir.join(".extension-pins.json"));
        s.pin("memory", "v1".into(), vec![], 1).unwrap();
        s.pin("memory", "v2".into(), vec![], 2).unwrap();      // re-approve new version
        assert!(!s.check("memory", "v1").approved);            // old hash no longer valid
        assert!(s.check("memory", "v2").approved);
    }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cd src-tauri && cargo test extension_pins`
Expected: FAIL — module/type not found.

- [ ] **Step 3: Implement `extension_pins.rs`**

```rust
// src-tauri/src/extension_pins.rs
//
// Persistent, Rust-owned extension pin ledger. Records (content-hash,
// capabilities) per extension name; the loader refuses any bundle that is
// unpinned or whose bytes don't match its pin. Lives at
// {app_data_dir}/.extension-pins.json — outside the agent-reachable workspace
// sandbox (sibling to .vault-salt), so a prompt-injected agent cannot forge it.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct ExtensionPin {
    pub hash: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, rename = "approvedAt")]
    pub approved_at_ms: i64,
}

#[derive(Serialize, Deserialize, Default)]
struct LedgerFile {
    version: u32,
    pins: HashMap<String, ExtensionPin>,
}

#[derive(Serialize)]
pub struct PinCheckResult {
    pub approved: bool,
    pub capabilities: Vec<String>,
}

pub struct ExtensionPinStore {
    inner: Mutex<HashMap<String, ExtensionPin>>,
    path: PathBuf,
}

impl ExtensionPinStore {
    pub fn load(path: PathBuf) -> Self {
        let pins = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<LedgerFile>(&text) {
                Ok(f) => f.pins,
                Err(e) => {
                    eprintln!("[pidroid] extension pin ledger parse error ({e}); starting empty");
                    HashMap::new()
                }
            },
            Err(_) => HashMap::new(), // missing file = empty ledger
        };
        Self { inner: Mutex::new(pins), path }
    }

    pub fn pin(&self, name: &str, hash: String, capabilities: Vec<String>, approved_at_ms: i64) -> Result<(), String> {
        {
            let mut map = self.inner.lock().map_err(|e| e.to_string())?;
            map.insert(name.to_string(), ExtensionPin { hash, capabilities, approved_at_ms });
        }
        self.persist()
    }

    pub fn check(&self, name: &str, hash: &str) -> PinCheckResult {
        let map = match self.inner.lock() { Ok(m) => m, Err(_) => return PinCheckResult { approved: false, capabilities: vec![] } };
        match map.get(name) {
            Some(pin) if pin.hash == hash => PinCheckResult { approved: true, capabilities: pin.capabilities.clone() },
            _ => PinCheckResult { approved: false, capabilities: vec![] },
        }
    }

    fn persist(&self) -> Result<(), String> {
        let map = self.inner.lock().map_err(|e| e.to_string())?;
        let file = LedgerFile { version: 1, pins: map.clone() };
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.path, text).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}
```

Add `mod extension_pins;` to `lib.rs` beside the other module declarations.

- [ ] **Step 4: Run to verify it passes**

Run: `cd src-tauri && cargo test extension_pins`
Expected: PASS (3 tests).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/extension_pins.rs src-tauri/src/lib.rs
git commit -m "Add persistent Rust-owned ExtensionPinStore"
```

---

### Task 2: Tauri commands + wire the store into the app

**Files:**
- Modify: `src-tauri/src/extension_pins.rs` (add the two `#[tauri::command]`s)
- Modify: `src-tauri/src/lib.rs` (construct + `manage` the store in `.setup()`; register commands)
- Test: none new (covered by Task 1 unit tests + the TS/Android integration downstream). Verify with `cargo check`.

**Interfaces:**
- Consumes: `ExtensionPinStore` (Task 1).
- Produces: `#[tauri::command] pin_extension(store: State<ExtensionPinStore>, name: String, hash: String, capabilities: Vec<String>, approved_at_ms: i64) -> Result<(), String>` and `#[tauri::command] check_extension_pin(store: State<ExtensionPinStore>, name: String, hash: String) -> PinCheckResult`. The store is constructed in `.setup()` at `app.path().app_data_dir()?.join(".extension-pins.json")` and `app.manage()`d — `app_data_dir()` resolves correctly on Android inside setup (used the same way by `sandbox_root`/`SandboxDriver`).

- [ ] **Step 1: Implement the commands** — append to `extension_pins.rs`:

```rust
#[tauri::command]
pub fn pin_extension(
    store: tauri::State<ExtensionPinStore>,
    name: String,
    hash: String,
    capabilities: Vec<String>,
    approved_at_ms: i64,
) -> Result<(), String> {
    store.pin(&name, hash, capabilities, approved_at_ms)
}

#[tauri::command]
pub fn check_extension_pin(
    store: tauri::State<ExtensionPinStore>,
    name: String,
    hash: String,
) -> PinCheckResult {
    store.check(&name, &hash)
}
```

- [ ] **Step 2: Construct + manage in `lib.rs` `.setup()`** — inside the `.setup(|app| { … })` closure (where the mount registry is built), before `Ok(())`:

```rust
            let pin_path = app
                .path()
                .app_data_dir()
                .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?
                .join(".extension-pins.json");
            app.manage(crate::extension_pins::ExtensionPinStore::load(pin_path));
```

(Import `tauri::Manager` if `app.path()`/`app.manage()` need it — check the existing setup block; the mount code already uses `app.manage(frozen)`, so `Manager` is in scope.)

Register both commands in the `invoke_handler!` list, after the `approval_policy` block:

```rust
            // extension_pins
            extension_pins::pin_extension,
            extension_pins::check_extension_pin,
```

- [ ] **Step 3: Verify it compiles**

Run: `cd src-tauri && cargo check && cargo test`
Expected: clean; all Rust tests green.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/extension_pins.rs src-tauri/src/lib.rs
git commit -m "Wire ExtensionPinStore commands + persistent app_data_dir ledger"
```

---

### Task 3: Extract `sha256Hex` to a shared util

**Files:**
- Create: `src/agent/extension-hash.ts`
- Modify: `src/agent/system-approvals.ts` (re-export or leave until Task 8 deletes it — see below)
- Test: `tests/extension-hash.test.ts`

**Interfaces:**
- Produces: `export async function sha256Hex(content: string): Promise<string>` — SHA-256 (Web Crypto) over the UTF-8 bytes of `content`, lowercase hex. Byte-for-byte identical to the current `system-approvals.ts` implementation (so pins written/verified are stable).

- [ ] **Step 1: Write the failing test** — `tests/extension-hash.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { sha256Hex } from "../src/agent/extension-hash";

describe("sha256Hex", () => {
  it("hashes UTF-8 bytes to lowercase hex (known vector)", async () => {
    // SHA-256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
    expect(await sha256Hex("abc")).toBe(
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
  });
  it("is stable and differs on any change", async () => {
    const a = await sha256Hex("module.exports = () => {}");
    const b = await sha256Hex("module.exports = () => {} ");
    expect(a).not.toBe(b);
    expect(await sha256Hex("module.exports = () => {}")).toBe(a);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/extension-hash.test.ts`
Expected: FAIL — module not found.

- [ ] **Step 3: Implement** — create `extension-hash.ts` by moving the exact `sha256Hex` body from `system-approvals.ts`:

```ts
// src/agent/extension-hash.ts
//
// SHA-256 over UTF-8 bytes → lowercase hex. The single hashing util shared by
// the write-time pin recorder and the load-time verifier, so the two hashes are
// always computed identically. Web Crypto is available in the main thread and
// Web Workers.
export async function sha256Hex(content: string): Promise<string> {
  const encoded = new TextEncoder().encode(content);
  const hashBuffer = await crypto.subtle.digest("SHA-256", encoded);
  return Array.from(new Uint8Array(hashBuffer))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}
```

(Leave `system-approvals.ts` alone for now — Task 8 deletes it. Do NOT import from `extension-hash.ts` into `system-approvals.ts`; they're independent until the delete.)

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/extension-hash.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/extension-hash.ts tests/extension-hash.test.ts
git commit -m "Add shared sha256Hex util for extension pinning"
```

---

### Task 4: Loader verifies the pin before eval

**Files:**
- Modify: `src/agent/opfs-resource-loader.ts`
- Test: `tests/extension-pin-verify.test.ts`

**Interfaces:**
- Consumes: `sha256Hex` (Task 3); an injected `checkPin: (name, hash) => Promise<{ approved: boolean; capabilities: string[] }>` on the `OPFSResourceLoader` constructor (new 4th param, defaulting to a "deny-all" that returns `{approved:false, capabilities:[]}` so tests/omission fail closed).
- Produces: user-bundle branch computes `sha256Hex(source)` after the primed `readFileSync` (line 158) and calls `await this.checkPin(extensionName, hash)`; if `!approved`, `throw` a clear error (caught by the existing per-bundle `try/catch` → recorded in `errors`, other bundles still load). Built-in factory branch is unchanged (trusted, no check).

- [ ] **Step 1: Write the failing test** — `tests/extension-pin-verify.test.ts`. Build an `OPFSResourceLoader` over an OPFS shadow tree containing one `.js` bundle (reuse the OPFS test harness from `tests/opfs-driver.test.ts` / `tests/node-fs-split-mounts.test.ts` — install a snapshot + register an `OpfsDriver`, write the bundle via the sync API). Inject a fake `checkPin`. Assert:
  - `checkPin` returning `{approved:true}` for the matching hash → the extension loads (appears in `result.extensions`).
  - `checkPin` returning `{approved:false}` → the bundle is refused (NOT in `extensions`; an entry in `result.errors` whose `error` mentions the refusal), and a second, pinned bundle in the same dir still loads (proves per-bundle skip).
  - the `hash` passed to `checkPin` equals `sha256Hex(<bundle source>)` (spy on the arg).

Model the OPFS setup precisely on an existing loader/opfs test; the bundle source can be `module.exports = () => ({ name: "x" })` (adjust to whatever minimal shape `loadExtensionFromFactory` accepts — check an existing extension-loading test for the accepted factory shape).

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/extension-pin-verify.test.ts`
Expected: FAIL — constructor has no `checkPin` param / no verification.

- [ ] **Step 3: Implement** — in `opfs-resource-loader.ts`:

Add the constructor param (4th), e.g.:
```ts
    private readonly checkPin: (name: string, hash: string) => Promise<{ approved: boolean; capabilities: string[] }>
      = async () => ({ approved: false, capabilities: [] }),
```
Import `sha256Hex` from `./extension-hash`. In the user-bundle `try` block, between the `readFileSync` (line 158) and the `new Function` eval (line 164), insert:
```ts
          const extensionName = entry.replace(/\.js$/, "");
          const hash = await sha256Hex(source);
          const pin = await this.checkPin(extensionName, hash);
          if (!pin.approved) {
            throw new Error(
              `refused: extension '${extensionName}' is not approved for this content ` +
              `(unpinned or modified since approval; hash ${hash.slice(0, 12)}…). Re-install to approve.`,
            );
          }
```
Move the existing `const extensionName = entry.replace(/\.js$/, "");` (line 175) up into this block (it's now needed earlier) and remove the duplicate. Keep everything else in the branch identical.

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/extension-pin-verify.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/opfs-resource-loader.ts tests/extension-pin-verify.test.ts
git commit -m "Loader refuses unpinned/modified extension bundles"
```

---

### Task 5: Dispatcher records a pin on approved extension-bundle write

**Files:**
- Modify: `src/agent/mount/layer-dispatcher.ts`
- Test: `tests/extension-pin-record.test.ts`

**Interfaces:**
- Consumes: `sha256Hex` (Task 3); an injected `recordExtensionPin: (name, hash, capabilities) => Promise<void>` on the `LayerDispatcher` constructor (new 5th param, default `async () => {}`).
- Produces: in `writeFile`, after `ensureApproved` resolves (i.e. the user approved) AND the target is an extension bundle (`path` under `/home/user/.pi/resources/extensions/` ending `.js`), compute `sha256Hex(<utf-8 decode of content>)` and `await this.recordExtensionPin(name, hash, [])` **before** dispatching the write. `name` = basename minus `.js`. Capabilities `[]` in Phase 2. Non-extension writes (settings, other resources) and non-approval writes record nothing.

- [ ] **Step 1: Write the failing tests** — append to a new `tests/extension-pin-record.test.ts` (reuse the dispatcher fakes from `tests/mount-layer2-policy.test.ts`: fake async driver, fake `invokeFn`, `ensureApproved` spy). Assert:
  - write to `/home/user/.pi/resources/extensions/memory.js` (approved) → `recordExtensionPin` called once with `("memory", sha256Hex("<content>"), [])`, and it is called BEFORE the driver's `writeFile` (order array), and after `ensureApproved`.
  - write to `/home/user/.pi/settings/global.json` (approved) → `recordExtensionPin` NOT called.
  - write to a resources non-`.js` path (e.g. `resources/skills/x/SKILL.md`) → `recordExtensionPin` NOT called.
  - write to the Rust `/` sandbox mount → `recordExtensionPin` NOT called.

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/extension-pin-record.test.ts`
Expected: FAIL — constructor has no `recordExtensionPin` param.

- [ ] **Step 3: Implement** — in `layer-dispatcher.ts`: add the 5th constructor param `private recordExtensionPin: (name: string, hash: string, capabilities: string[]) => Promise<void> = async () => {}`. Import `sha256Hex` from `../extension-hash`. Add a helper:
```ts
const EXT_BUNDLE_RE = /^\/home\/user\/\.pi\/resources\/extensions\/([^/]+)\.js$/;
```
In `writeFile`, after `if (decision.requiresApproval) { await this.ensureApproved(...); }` and before the dispatch:
```ts
    const extMatch = decision.requiresApproval ? EXT_BUNDLE_RE.exec(path) : null;
    if (extMatch) {
      const name = extMatch[1]!;
      const hash = await sha256Hex(new TextDecoder().decode(content));
      await this.recordExtensionPin(name, hash, []);
    }
```
(Gating on `decision.requiresApproval` ensures we only pin writes that actually passed the approval sheet.)

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/extension-pin-record.test.ts tests/mount-layer2-policy.test.ts`
Expected: PASS (new tests + the Phase-1 dispatcher tests still green — the new 5th param defaults, so existing constructions compile).

- [ ] **Step 5: Commit**

```bash
git add src/agent/mount/layer-dispatcher.ts tests/extension-pin-record.test.ts
git commit -m "Dispatcher records a content pin on approved extension write"
```

---

### Task 6: Wire the worker (checkPin + recordExtensionPin) and retire the OPFS ledger

**Files:**
- Modify: `src/agent/worker.ts`
- Test: none new (integration verified by build + Playwright/Android). Verify with `npm run build` + `npm test`.

**Interfaces:**
- Consumes: everything above.
- Produces: `checkPin`/`recordExtensionPin` closures backed by `invoke`, threaded into the `LayerDispatcher` (5th arg) and `OPFSResourceLoader` (4th arg). The boot-time `writeSystemApprovals(PATH_APPROVALS_JSON, …)` call and its `primeSyncHandle(pathParts(PATH_APPROVALS_JSON))` are removed (the OPFS ledger is retired).

- [ ] **Step 1: Implement** — in `worker.ts`:

Define near the dispatcher wiring (after `ensureApproved`):
```ts
  const recordExtensionPin = (name: string, hash: string, capabilities: string[]): Promise<void> =>
    invoke("pin_extension", { name, hash, capabilities, approvedAtMs: Date.now() });
  const checkPin = (name: string, hash: string): Promise<{ approved: boolean; capabilities: string[] }> =>
    invoke("check_extension_pin", { name, hash });
```
Pass `recordExtensionPin` as the `LayerDispatcher`'s 5th arg, and `checkPin` as the `OPFSResourceLoader`'s 4th constructor arg (find the `new OPFSResourceLoader(...)` call and append it).

Remove the OPFS-ledger boot write: delete the `await primeSyncHandle(pathParts(PATH_APPROVALS_JSON));` line and the `try { await writeSystemApprovals(PATH_APPROVALS_JSON, [{ name: "permission-gate", … }]); } catch { … }` block, plus the now-unused imports (`writeSystemApprovals`, `PATH_APPROVALS_JSON`, and `permissionGateSource`/its `?raw` import if unused elsewhere — let `noUnusedLocals` guide you).

Note the `approvedAtMs: Date.now()` on the invoke — the store takes `approved_at_ms` (serde renames camelCase↔snake at the IPC boundary; Tauri commands accept camelCase arg keys by default, so pass `approvedAtMs`). Confirm the Tauri arg-name convention against an existing command call in worker.ts (e.g. how `approval_enforce` args are passed) and match it.

- [ ] **Step 2: Verify build + suite**

Run: `npm run build && npm test`
Expected: type-checks clean; full suite green. Fix any test that constructed `OPFSResourceLoader`/`LayerDispatcher` positionally and now needs the new trailing arg (the defaults should keep most compiling; update any that broke).

- [ ] **Step 3: Commit**

```bash
git add src/agent/worker.ts
git commit -m "Wire pin check/record into worker; retire OPFS approvals ledger"
```

---

### Task 7: Delete the dead `system-approvals.ts`

**Files:**
- Delete: `src/agent/system-approvals.ts`
- Delete/adjust: `tests/system-approvals.test.ts` (if it exists)
- Test: build + suite green.

**Interfaces:**
- Consumes: confirmation from Task 6 that nothing imports `system-approvals.ts` anymore.

- [ ] **Step 1: Confirm no importers** — Run: `git grep -n "system-approvals\|writeSystemApprovals\|buildApprovalEntry" -- src tests`. Expected: only `system-approvals.ts` itself and its own test. If anything in `src/` still imports it, STOP and report — Task 6 missed a caller.

- [ ] **Step 2: Delete** the module and its dedicated test file. If `tests/system-approvals.test.ts` covered `sha256Hex`, that behavior is now covered by `tests/extension-hash.test.ts` (Task 3) — no coverage lost.

- [ ] **Step 3: Verify**

Run: `npm run build && npm test`
Expected: clean + green.

- [ ] **Step 4: Commit**

```bash
git rm src/agent/system-approvals.ts tests/system-approvals.test.ts
git commit -m "Remove dead OPFS approvals ledger module"
```

---

### Task 8: Playwright E2E — pin round-trip + tamper/unpinned refusal

**Files:**
- Create: `tests/e2e/extension-pin.spec.ts`
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (add `pin_extension`/`check_extension_pin` mirroring the Rust store: an in-mock `Map<name,{hash,capabilities}>`; `check` returns approved iff name present and hash equal)

**Interfaces:**
- Consumes: the running app with Phase-2 wiring.

- [ ] **Step 1: Write the spec** — assert, driving the agent write tool via mock LLM (reuse `tests/e2e/extension-write-gate.spec.ts` patterns):
  1. **Approve+load:** write `resources/extensions/probe.js`, approve the write sheet → a pin is recorded (mock store) → on the next session/`loadExtensionsAsync`, the bundle loads (its command/tool appears / no refusal diagnostic).
  2. **Tamper:** with a pin present for `probe.js@hashA`, replace the mock's stored bundle bytes with different content (or record a pin for a different hash) → loader refuses (diagnostic mentions "not approved"/"modified"); the extension does NOT load.
  3. **Unpinned:** a bundle present with no pin → refused.

  Ensure the mock's `check_extension_pin` compares the hash of the CURRENT bundle bytes against the stored pin (so tampering flips it to refused).

- [ ] **Step 2: Run**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npm run test:e2e -- extension-pin` (adjust `chromium-<n>`).
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/extension-pin.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "E2E: extension pin round-trip + tamper/unpinned refusal"
```

---

### Task 9: Android emulator verification (MANDATORY)

**Files:**
- Create: `tests/android/extension-pin.spec.ts`

**Interfaces:**
- Consumes: real Android WebView + real Tauri IPC + real `ExtensionPinStore` (real persistent JSON file).

- [ ] **Step 1: Ensure an emulator is running** — `$HOME/Android/Sdk/platform-tools/adb devices`; if empty, start one (`emulator -list-avds` → `emulator -avd <name> -no-snapshot-load &` → `adb wait-for-device`). If genuinely unavailable, REPORT BLOCKED — author the spec, statically verify (`tsc`), and defer the on-device run to CI. Do NOT fabricate a pass.

- [ ] **Step 2: Write the spec** — model on `tests/android/extension-write-gate.spec.ts`. Cover: (a) real write+approve over Tauri IPC → real `pin_extension` → reload loads the bundle; (b) hash-mismatch (rewrite the bundle bytes without re-approving) → real `check_extension_pin` refuses on reload; (c) **persistence across worker restart** — force-stop + relaunch (NOT clear-data, so the Rust ledger file survives), confirm the previously-approved bundle still loads without re-approval (proves the pin persisted to disk). This last case is the worker-restart/persistence bug shape.

- [ ] **Step 3: Run** — `npm run test:android -- extension-pin` (or full `npm run test:android`). Expected: PASS. 3-cycle iteration limit, but run at least once if an emulator exists.

- [ ] **Step 4: Commit**

```bash
git add tests/android/extension-pin.spec.ts
git commit -m "Android: extension pin round-trip, tamper refusal, restart persistence"
```

---

### Task 10: Docs + final verification

**Files:**
- Modify: `docs/architecture/security.md` (the ledger is now Rust-owned + persistent; loader hash-pins; add to the Phase-1 mount-policy section)
- Modify: the spec's §8 status note if useful (mark Phase 2 delivered)

- [ ] **Step 1:** Update `docs/architecture/security.md`: the approval ledger moved from OPFS (`.approvals.json`, was write-only) to a Rust-owned persistent file at `{app_data_dir}/.extension-pins.json` (outside the workspace sandbox); extension bundles are SHA-256 pinned at write-approval and the loader refuses unpinned/modified bundles; note this is the Phase-2 "Rust-enforced teeth" over Phase-1's guardrail, and that capabilities in the pin are populated in Phase 3. Reference spec §8/§17.6.

- [ ] **Step 2: Full verification** — capture real output:
  - `npm run build`
  - `npm test` (report file/test counts)
  - `cd src-tauri && cargo test && cargo check`
  Do not claim green without the summary lines. Note `npm run test:android` status (run or BLOCKED per Task 9).

- [ ] **Step 3: Commit + push**

```bash
git add docs/architecture/security.md docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md
git commit -m "Document Rust-owned pinned ledger (Phase 2)"
git push -u origin claude/extension-authoring-security-l2rqy4
```

---

## Self-Review notes

- **Spec coverage (§14 Phase-2 slice):** ledger moved to Rust-owned persistent state (Tasks 1-2, 6) ✓; `(hash, capabilities)` pin (Tasks 1, 5) ✓; loader verifies + refuses unpinned/modified (Task 4) ✓; retire OPFS ledger (Tasks 6-7) ✓. Capability *values* stay `[]` (Phase 3 populates) — intentional.
- **Fail-closed everywhere:** loader default `checkPin` denies; `check` returns `approved:false` on lock poisoning or parse error; unpinned pre-existing bundles refused. Tested at unit (Task 4), E2E (Task 8), Android (Task 9).
- **Persistence** (the bug shape): Rust unit test `pin_persists_across_reload` (Task 1) + Android restart test (Task 9).
- **Hash domain consistency:** one `sha256Hex` util (Task 3) used by both recorder (Task 5) and verifier (Task 4), both over the `.js` bundle string.
- **#67 priming:** verify inserts after the already-primed read (Task 4); no new unprimed read; canary stays absent.
- **Type/name consistency:** `pin_extension(name, hash, capabilities, approved_at_ms)` ↔ worker `invoke("pin_extension", { name, hash, capabilities, approvedAtMs })`; `check_extension_pin` returns `{ approved, capabilities }` ↔ TS `{ approved: boolean; capabilities: string[] }`; loader key and dispatcher name both `entry/basename minus .js`.
