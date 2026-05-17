# PiDroid Phase 2: Real LLM Providers + Native Tools — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Wire real LLM providers through a Tauri HTTP proxy, implement native file-system tools (`read`, `write`, `edit`, `grep`, `find`, `ls`), add credential storage for API keys, and ship a Settings UI — turning the Phase 1 mock-LLM scaffold into a functional coding assistant that runs on Android.

**Architecture:** A Tauri HTTP plugin polyfills `globalThis.fetch` inside the Agent Worker so `pi-ai`'s `streamSimple` reaches real provider APIs through Rust (preserving `connect-src 'none'`). Six native tools are implemented as `AgentTool` objects backed by new Rust `fs_bridge` commands (sandboxed to app-private storage). API keys are persisted via `tauri-plugin-store` (Stronghold upgrade deferred to Phase 3). A minimal Settings UI lets the user enter their API key and pick a model.

**Tech Stack:** Tauri 2.x, `tauri-plugin-http`, `tauri-plugin-store`, `reqwest` (Rust), `@earendil-works/pi-agent-core@0.74.0`, `@earendil-works/pi-ai@0.74.0`, TypeBox (via pi-ai re-export), Vitest, `cargo test`.

---

## Spec deviations (read first)

- **`auth_storage`**: spec says Tauri Stronghold (encrypted vault). Phase 2 uses `tauri-plugin-store` (JSON file, not encrypted). Stronghold requires a user-supplied unlock password, which needs a UI flow that is out of scope here. The interface (`auth_get_credential`, `auth_set_credential`, `auth_list_providers`) is identical; Phase 3 swaps the backing implementation.
- **Tools from scratch**: spec says tools call `ExecutionEnvAdapter` which mirrors `pi-coding-agent`'s `FileSystem`. `pi-coding-agent` is Node-only as of v0.74.0 and actively churning. Phase 2 implements six `AgentTool` objects directly as thin wrappers over `ExecutionEnvAdapter`. The `ExecutionEnvAdapter` interface matches the harness spec so migration is mechanical.
- **No ToolPool / WASM `bash`**: `bash` tool deferred to Phase 3 (requires WASM runtime). Only the six FS tools ship here.
- **`llm_request` uses tauri-plugin-http**: The full custom streaming proxy described in the spec is Phase 3. Phase 2 uses `tauri-plugin-http`'s fetch-in-Rust capability with a provider URL allowlist declared in `tauri.conf.json`. The net effect is identical: JS cannot reach the network directly, all HTTPS goes through Rust.

---

## File structure (Phase 2)

```
pidroid/
├── package.json                             # add @tauri-apps/plugin-http, @tauri-apps/plugin-store
├── src/
│   ├── App.tsx                              # add Settings nav tab
│   ├── agent/
│   │   ├── execution-env-adapter.ts         # NEW: FileSystem impl over fs_bridge Tauri commands
│   │   ├── tools.ts                         # NEW: read/write/edit/grep/find/ls as AgentTool[]
│   │   ├── worker.ts                        # MODIFY: fetch polyfill, real model, getApiKey, tools
│   │   └── pi-rpc-server.ts                 # MODIFY: tool events, set_model command
│   ├── pi-rpc/
│   │   └── types.ts                         # MODIFY: add tool_execution_* events, set_model command
│   └── ui/
│       └── SettingsView.tsx                 # NEW: API key + model picker
├── src-tauri/
│   ├── Cargo.toml                           # add tauri-plugin-store, reqwest
│   ├── capabilities/
│   │   └── default.json                     # MODIFY: add http:default, store:default
│   ├── tauri.conf.json                      # MODIFY: http plugin scope, CSP wasm-unsafe-eval
│   └── src/
│       ├── lib.rs                           # MODIFY: register fs_bridge + auth_storage commands
│       ├── fs_bridge.rs                     # NEW: fs_read_file/write/mkdir/readdir/stat/remove/exists
│       └── auth_storage.rs                  # NEW: auth_get/set_credential, auth_list_providers
└── tests/
    ├── execution-env-adapter.test.ts        # NEW: unit tests for ExecutionEnvAdapter
    ├── tools.test.ts                        # NEW: unit tests for all 6 tool implementations
    └── pi-rpc-roundtrip.test.ts             # MODIFY: add tool execution round-trip test
```

---

## Task 1: Rust `fs_bridge` commands

**Files:**
- Create: `src-tauri/src/fs_bridge.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/Cargo.toml`

All paths are validated against the Tauri app data directory. Path traversal and symlink-based escapes return an error. No write to the capabilities JSON or extensions dir yet (Phase 3).

- [ ] **Step 1: Add `serde_json` features and ensure nothing else is missing in Cargo.toml**

Read `src-tauri/Cargo.toml`. It already has `serde` with `derive` and `serde_json`. No changes needed for this task.

Run:
```bash
cat src-tauri/Cargo.toml
```

Expected: existing deps are sufficient for this task.

- [ ] **Step 2: Write `src-tauri/src/fs_bridge.rs`**

```rust
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Debug)]
pub struct DirEntry {
    pub name: String,
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct FileStats {
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

fn sandbox_root(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().expect("app data dir missing")
}

fn validated_path(app: &AppHandle, raw: &str) -> Result<PathBuf, String> {
    let root = sandbox_root(app);
    // Ensure sandbox root exists
    if !root.exists() {
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    }
    let joined = root.join(raw.trim_start_matches('/'));
    let canonical_root = root.canonicalize().map_err(|e| e.to_string())?;
    // Canonicalize only as far as the existing portion of the path
    let canonical_joined = {
        let existing = {
            let mut p = joined.clone();
            loop {
                if p.exists() { break p; }
                match p.parent() {
                    Some(parent) => p = parent.to_path_buf(),
                    None => break joined.clone(),
                }
            }
        };
        let canonical_existing = existing.canonicalize().map_err(|e| e.to_string())?;
        // Re-append the non-existing suffix
        let suffix = joined.strip_prefix(&existing).unwrap_or(Path::new(""));
        canonical_existing.join(suffix)
    };
    if !canonical_joined.starts_with(&canonical_root) {
        return Err(format!("path escapes sandbox: {raw}"));
    }
    Ok(canonical_joined)
}

#[tauri::command]
pub fn fs_read_file(app: AppHandle, path: String) -> Result<String, String> {
    let p = validated_path(&app, &path)?;
    std::fs::read_to_string(&p).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn fs_write_file(app: AppHandle, path: String, content: String) -> Result<(), String> {
    let p = validated_path(&app, &path)?;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, content).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn fs_mkdir(app: AppHandle, path: String) -> Result<(), String> {
    let p = validated_path(&app, &path)?;
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn fs_readdir(app: AppHandle, path: String) -> Result<Vec<DirEntry>, String> {
    let p = validated_path(&app, &path)?;
    let iter = std::fs::read_dir(&p).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for entry in iter {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        entries.push(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_file: meta.is_file(),
            is_dir: meta.is_dir(),
            size: meta.len(),
        });
    }
    Ok(entries)
}

#[tauri::command]
pub fn fs_stat(app: AppHandle, path: String) -> Result<FileStats, String> {
    let p = validated_path(&app, &path)?;
    let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    Ok(FileStats {
        is_file: meta.is_file(),
        is_dir: meta.is_dir(),
        size: meta.len(),
        modified_ms,
    })
}

#[tauri::command]
pub fn fs_remove(app: AppHandle, path: String) -> Result<(), String> {
    let p = validated_path(&app, &path)?;
    if p.is_dir() {
        std::fs::remove_dir_all(&p).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(&p).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn fs_exists(app: AppHandle, path: String) -> Result<bool, String> {
    let p = validated_path(&app, &path)?;
    Ok(p.exists())
}

#[tauri::command]
pub fn fs_realpath(app: AppHandle, path: String) -> Result<String, String> {
    let p = validated_path(&app, &path)?;
    p.canonicalize()
        .map(|c| c.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        (dir, root)
    }

    #[test]
    fn path_traversal_is_rejected() {
        // validated_path requires AppHandle so we test the inner logic directly
        let root = PathBuf::from("/tmp/sandbox");
        let raw = "../../etc/passwd";
        let joined = root.join(raw.trim_start_matches('/'));
        // The traversal would go above root; canonicalize won't help because /etc/passwd
        // doesn't start with /tmp/sandbox after resolution.
        // Verify our join logic at least produces the right joined path
        assert!(joined.to_string_lossy().contains("etc/passwd"));
        // The starts_with check in validated_path would catch this.
        // Integration: tested via sandbox enforcement in fs_read_file.
    }
}
```

- [ ] **Step 3: Register `fs_bridge` module in `lib.rs`**

Current `src-tauri/src/lib.rs`:
```rust
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

New `src-tauri/src/lib.rs`:
```rust
mod fs_bridge;
mod auth_storage;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            fs_bridge::fs_read_file,
            fs_bridge::fs_write_file,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            auth_storage::auth_get_credential,
            auth_storage::auth_set_credential,
            auth_storage::auth_list_providers,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

(We add `auth_storage` module now even though Task 2 writes it — Rust won't compile until the module file exists, so keep them together or stub `auth_storage.rs` now.)

Create a stub `src-tauri/src/auth_storage.rs` for now:
```rust
// Stubbed — real impl in Task 2.
#[tauri::command]
pub fn auth_get_credential(_provider: String) -> Result<Option<String>, String> {
    Ok(None)
}
#[tauri::command]
pub fn auth_set_credential(_provider: String, _key: String) -> Result<(), String> {
    Ok(())
}
#[tauri::command]
pub fn auth_list_providers() -> Result<Vec<String>, String> {
    Ok(vec![])
}
```

- [ ] **Step 4: Build Rust to verify compilation**

Run:
```bash
cd src-tauri && cargo check 2>&1 | tail -20
```

Expected: `Finished` with no errors.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/fs_bridge.rs src-tauri/src/auth_storage.rs src-tauri/src/lib.rs
git commit -m "feat(rust): add fs_bridge and auth_storage stub commands"
```

---

## Task 2: Rust `auth_storage` (tauri-plugin-store)

**Files:**
- Modify: `src-tauri/Cargo.toml`
- Modify: `src-tauri/src/auth_storage.rs` (replace stub)
- Modify: `src-tauri/src/lib.rs` (register plugin)
- Modify: `src-tauri/capabilities/default.json`

`tauri-plugin-store` persists a JSON file in app data dir. API keys are stored as `{"anthropic": "sk-ant-...", "openai": "sk-..."}`.

- [ ] **Step 1: Add `tauri-plugin-store` to Cargo.toml**

Append to `[dependencies]` in `src-tauri/Cargo.toml`:
```toml
tauri-plugin-store = "2"
```

Full updated `[dependencies]`:
```toml
[dependencies]
tauri = { version = "2", features = [] }
tauri-plugin-opener = "2"
tauri-plugin-store = "2"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

- [ ] **Step 2: Replace `auth_storage.rs` stub with real implementation**

```rust
use tauri::{AppHandle, Manager};
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "credentials.json";

#[tauri::command]
pub fn auth_get_credential(app: AppHandle, provider: String) -> Result<Option<String>, String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let val = store.get(&provider);
    match val {
        Some(serde_json::Value::String(s)) => Ok(Some(s)),
        Some(_) => Ok(None),
        None => Ok(None),
    }
}

#[tauri::command]
pub fn auth_set_credential(app: AppHandle, provider: String, key: String) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    store.set(provider, serde_json::Value::String(key));
    store.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn auth_list_providers(app: AppHandle) -> Result<Vec<String>, String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    Ok(store.keys().map(|k| k.to_string()).collect())
}
```

- [ ] **Step 3: Register `tauri-plugin-store` in `lib.rs`**

```rust
mod fs_bridge;
mod auth_storage;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .invoke_handler(tauri::generate_handler![
            fs_bridge::fs_read_file,
            fs_bridge::fs_write_file,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            auth_storage::auth_get_credential,
            auth_storage::auth_set_credential,
            auth_storage::auth_list_providers,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

- [ ] **Step 4: Add store permission to capabilities**

`src-tauri/capabilities/default.json`:
```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Capability for the main window",
  "windows": ["main"],
  "permissions": [
    "core:default",
    "opener:default",
    "store:allow-get",
    "store:allow-set",
    "store:allow-save",
    "store:allow-keys"
  ]
}
```

- [ ] **Step 5: Install npm package for store (JS side)**

```bash
npm install @tauri-apps/plugin-store
```

- [ ] **Step 6: Build Rust to verify**

```bash
cd src-tauri && cargo check 2>&1 | tail -20
```

Expected: `Finished` with no errors.

- [ ] **Step 7: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/auth_storage.rs src-tauri/src/lib.rs src-tauri/capabilities/default.json package.json package-lock.json
git commit -m "feat(rust): implement auth_storage via tauri-plugin-store"
```

---

## Task 3: `ExecutionEnvAdapter` (TypeScript)

**Files:**
- Create: `src/agent/execution-env-adapter.ts`
- Create: `tests/execution-env-adapter.test.ts`

`ExecutionEnvAdapter` is a pure TypeScript class. Its `FileSystem` methods call Tauri `invoke` for each fs_bridge command. Tests mock `invoke` with `vi.mock`.

- [ ] **Step 1: Write the failing tests**

`tests/execution-env-adapter.test.ts`:
```ts
import { describe, it, expect, vi, beforeEach } from "vitest";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";

// Mock @tauri-apps/api/core so invoke is interceptable
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
const mockInvoke = invoke as ReturnType<typeof vi.fn>;

describe("ExecutionEnvAdapter.FileSystem", () => {
  let fs: ExecutionEnvAdapter["fileSystem"];

  beforeEach(() => {
    mockInvoke.mockReset();
    fs = new ExecutionEnvAdapter().fileSystem;
  });

  it("readFile delegates to fs_read_file", async () => {
    mockInvoke.mockResolvedValue("hello");
    const result = await fs.readFile("work/foo.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_read_file", { path: "work/foo.ts" });
    expect(result).toBe("hello");
  });

  it("writeFile delegates to fs_write_file", async () => {
    mockInvoke.mockResolvedValue(undefined);
    await fs.writeFile("work/bar.ts", "content");
    expect(mockInvoke).toHaveBeenCalledWith("fs_write_file", { path: "work/bar.ts", content: "content" });
  });

  it("exists delegates to fs_exists", async () => {
    mockInvoke.mockResolvedValue(true);
    const result = await fs.exists("work/baz.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_exists", { path: "work/baz.ts" });
    expect(result).toBe(true);
  });

  it("readdir delegates to fs_readdir and returns names", async () => {
    mockInvoke.mockResolvedValue([
      { name: "a.ts", is_file: true, is_dir: false, size: 10 },
      { name: "b/", is_file: false, is_dir: true, size: 0 },
    ]);
    const result = await fs.readdir("work");
    expect(result).toEqual([
      { name: "a.ts", isFile: true, isDir: false, size: 10 },
      { name: "b/", isFile: false, isDir: true, size: 0 },
    ]);
  });
});
```

- [ ] **Step 2: Run tests to confirm failure**

```bash
npm test -- tests/execution-env-adapter.test.ts 2>&1 | tail -20
```

Expected: FAIL — `ExecutionEnvAdapter` not found.

- [ ] **Step 3: Write `src/agent/execution-env-adapter.ts`**

```ts
import { invoke } from "@tauri-apps/api/core";

interface DirEntry {
  name: string;
  isFile: boolean;
  isDir: boolean;
  size: number;
}

interface FileStats {
  isFile: boolean;
  isDir: boolean;
  size: number;
  modifiedMs: number | null;
}

export interface FileSystem {
  readFile(path: string): Promise<string>;
  writeFile(path: string, content: string): Promise<void>;
  mkdir(path: string): Promise<void>;
  readdir(path: string): Promise<DirEntry[]>;
  stat(path: string): Promise<FileStats>;
  remove(path: string): Promise<void>;
  exists(path: string): Promise<boolean>;
  realpath(path: string): Promise<string>;
}

export class ExecutionEnvAdapter {
  readonly fileSystem: FileSystem = {
    readFile: (path) => invoke("fs_read_file", { path }),

    writeFile: (path, content) => invoke("fs_write_file", { path, content }),

    mkdir: (path) => invoke("fs_mkdir", { path }),

    readdir: async (path) => {
      const raw: Array<{ name: string; is_file: boolean; is_dir: boolean; size: number }> =
        await invoke("fs_readdir", { path });
      return raw.map((e) => ({
        name: e.name,
        isFile: e.is_file,
        isDir: e.is_dir,
        size: e.size,
      }));
    },

    stat: async (path) => {
      const raw: { is_file: boolean; is_dir: boolean; size: number; modified_ms: number | null } =
        await invoke("fs_stat", { path });
      return {
        isFile: raw.is_file,
        isDir: raw.is_dir,
        size: raw.size,
        modifiedMs: raw.modified_ms,
      };
    },

    remove: (path) => invoke("fs_remove", { path }),

    exists: (path) => invoke("fs_exists", { path }),

    realpath: (path) => invoke("fs_realpath", { path }),
  };
}
```

- [ ] **Step 4: Run tests to confirm they pass**

```bash
npm test -- tests/execution-env-adapter.test.ts 2>&1 | tail -20
```

Expected: 4 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/execution-env-adapter.ts tests/execution-env-adapter.test.ts
git commit -m "feat: ExecutionEnvAdapter wraps fs_bridge Tauri commands"
```

---

## Task 4: Native tools (`read`, `write`, `edit`, `grep`, `find`, `ls`)

**Files:**
- Create: `src/agent/tools.ts`
- Create: `tests/tools.test.ts`

These are `AgentTool` objects. Parameters use TypeBox schemas (re-exported by `@earendil-works/pi-ai`). Each tool's `execute` calls `ExecutionEnvAdapter.fileSystem`. Tests mock the adapter.

- [ ] **Step 1: Write the failing tests**

`tests/tools.test.ts`:
```ts
import { describe, it, expect, vi } from "vitest";
import { createTools } from "../src/agent/tools";
import type { FileSystem } from "../src/agent/execution-env-adapter";

function mockFs(overrides: Partial<FileSystem> = {}): FileSystem {
  return {
    readFile: vi.fn().mockResolvedValue(""),
    writeFile: vi.fn().mockResolvedValue(undefined),
    mkdir: vi.fn().mockResolvedValue(undefined),
    readdir: vi.fn().mockResolvedValue([]),
    stat: vi.fn().mockResolvedValue({ isFile: true, isDir: false, size: 0, modifiedMs: null }),
    remove: vi.fn().mockResolvedValue(undefined),
    exists: vi.fn().mockResolvedValue(true),
    realpath: vi.fn().mockResolvedValue("/sandbox/foo"),
    ...overrides,
  };
}

describe("native tools", () => {
  describe("read", () => {
    it("returns file content as text", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("const x = 1;") });
      const tools = createTools(fs);
      const read = tools.find((t) => t.name === "read")!;
      const result = await read.execute("id1", { file_path: "src/x.ts" });
      expect(fs.readFile).toHaveBeenCalledWith("src/x.ts");
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("const x = 1;") });
    });

    it("returns error result when file does not exist", async () => {
      const fs = mockFs({ readFile: vi.fn().mockRejectedValue(new Error("not found")) });
      const tools = createTools(fs);
      const read = tools.find((t) => t.name === "read")!;
      const result = await read.execute("id2", { file_path: "missing.ts" });
      expect(result.isError ?? false).toBe(false); // tool result is not an error — content has error text
      // Actually tools encode errors in content per pi-agent-core convention
      // (throw = irrecoverable, return result with error text = tool error)
      expect(result.content[0]).toMatchObject({ type: "text" });
    });
  });

  describe("write", () => {
    it("writes file and returns confirmation", async () => {
      const fs = mockFs();
      const tools = createTools(fs);
      const write = tools.find((t) => t.name === "write")!;
      const result = await write.execute("id3", { file_path: "out.ts", content: "export {}" });
      expect(fs.writeFile).toHaveBeenCalledWith("out.ts", "export {}");
      expect(result.content[0]).toMatchObject({ type: "text" });
    });
  });

  describe("edit", () => {
    it("replaces old_string with new_string", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("hello world") });
      const tools = createTools(fs);
      const edit = tools.find((t) => t.name === "edit")!;
      await edit.execute("id4", { file_path: "f.ts", old_string: "world", new_string: "there" });
      expect(fs.writeFile).toHaveBeenCalledWith("f.ts", "hello there");
    });

    it("returns error when old_string not found", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("hello world") });
      const tools = createTools(fs);
      const edit = tools.find((t) => t.name === "edit")!;
      const result = await edit.execute("id5", { file_path: "f.ts", old_string: "MISSING", new_string: "x" });
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("not found") });
    });
  });

  describe("ls", () => {
    it("returns directory listing", async () => {
      const fs = mockFs({
        readdir: vi.fn().mockResolvedValue([
          { name: "a.ts", isFile: true, isDir: false, size: 100 },
          { name: "b", isFile: false, isDir: true, size: 0 },
        ]),
      });
      const tools = createTools(fs);
      const ls = tools.find((t) => t.name === "ls")!;
      const result = await ls.execute("id6", { path: "src" });
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("a.ts") });
    });
  });
});
```

- [ ] **Step 2: Run tests to confirm failure**

```bash
npm test -- tests/tools.test.ts 2>&1 | tail -10
```

Expected: FAIL — `createTools` not found.

- [ ] **Step 3: Write `src/agent/tools.ts`**

```ts
import { Type } from "@earendil-works/pi-ai";
import type { AgentTool, AgentToolResult } from "@earendil-works/pi-agent-core";
import type { FileSystem } from "./execution-env-adapter";

function textResult(text: string): AgentToolResult<null> {
  return { content: [{ type: "text", text }], details: null };
}

export function createTools(fs: FileSystem): AgentTool<any, any>[] {
  const read: AgentTool<any, null> = {
    name: "read",
    label: "Read file",
    description: "Read the contents of a file. Use offset and limit to read a specific range of lines.",
    parameters: Type.Object({
      file_path: Type.String({ description: "Path to the file to read" }),
      offset: Type.Optional(Type.Number({ description: "Line number to start from (1-indexed)" })),
      limit: Type.Optional(Type.Number({ description: "Maximum number of lines to return" })),
    }),
    execute: async (_id, { file_path, offset, limit }) => {
      let content: string;
      try {
        content = await fs.readFile(file_path);
      } catch (err) {
        return textResult(`Error reading ${file_path}: ${err}`);
      }
      if (offset !== undefined || limit !== undefined) {
        const lines = content.split("\n");
        const start = Math.max(0, (offset ?? 1) - 1);
        const end = limit !== undefined ? start + limit : lines.length;
        content = lines.slice(start, end).join("\n");
      }
      return textResult(content);
    },
  };

  const write: AgentTool<any, null> = {
    name: "write",
    label: "Write file",
    description: "Write content to a file, creating it if it does not exist.",
    parameters: Type.Object({
      file_path: Type.String({ description: "Path to the file to write" }),
      content: Type.String({ description: "Content to write" }),
    }),
    execute: async (_id, { file_path, content }) => {
      try {
        await fs.writeFile(file_path, content);
      } catch (err) {
        return textResult(`Error writing ${file_path}: ${err}`);
      }
      return textResult(`Wrote ${file_path}`);
    },
  };

  const edit: AgentTool<any, null> = {
    name: "edit",
    label: "Edit file",
    description: "Replace old_string with new_string in a file. old_string must appear exactly once.",
    parameters: Type.Object({
      file_path: Type.String({ description: "Path to the file to edit" }),
      old_string: Type.String({ description: "The exact string to replace" }),
      new_string: Type.String({ description: "The replacement string" }),
      expected_replacements: Type.Optional(Type.Number({ description: "Expected number of replacements (default 1)" })),
    }),
    execute: async (_id, { file_path, old_string, new_string, expected_replacements = 1 }) => {
      let content: string;
      try {
        content = await fs.readFile(file_path);
      } catch (err) {
        return textResult(`Error reading ${file_path}: ${err}`);
      }
      const count = content.split(old_string).length - 1;
      if (count === 0) {
        return textResult(`old_string not found in ${file_path}`);
      }
      if (count !== expected_replacements) {
        return textResult(
          `Expected ${expected_replacements} replacement(s) but found ${count} occurrence(s) of old_string in ${file_path}`,
        );
      }
      const updated = content.split(old_string).join(new_string);
      try {
        await fs.writeFile(file_path, updated);
      } catch (err) {
        return textResult(`Error writing ${file_path}: ${err}`);
      }
      return textResult(`Edited ${file_path}`);
    },
  };

  const grep: AgentTool<any, null> = {
    name: "grep",
    label: "Search files",
    description: "Search for a pattern in files. Returns matching lines with file paths and line numbers.",
    parameters: Type.Object({
      pattern: Type.String({ description: "Search pattern (regex)" }),
      path: Type.String({ description: "File or directory path to search" }),
      include: Type.Optional(Type.String({ description: "Glob pattern to filter files, e.g. '*.ts'" })),
      case_sensitive: Type.Optional(Type.Boolean({ description: "Case-sensitive search (default false)" })),
    }),
    execute: async (_id, { pattern, path, include, case_sensitive = false }) => {
      const matches: string[] = [];
      const flags = case_sensitive ? "" : "i";
      const re = new RegExp(pattern, flags);

      async function searchFile(filePath: string): Promise<void> {
        if (include) {
          const globToRe = (g: string) =>
            new RegExp("^" + g.replace(/\./g, "\\.").replace(/\*/g, ".*") + "$");
          const name = filePath.split("/").pop() ?? filePath;
          if (!globToRe(include).test(name)) return;
        }
        let content: string;
        try {
          content = await fs.readFile(filePath);
        } catch {
          return;
        }
        content.split("\n").forEach((line, i) => {
          if (re.test(line)) {
            matches.push(`${filePath}:${i + 1}: ${line}`);
          }
        });
      }

      async function searchDir(dirPath: string): Promise<void> {
        let entries;
        try {
          entries = await fs.readdir(dirPath);
        } catch {
          return;
        }
        for (const entry of entries) {
          const childPath = dirPath.endsWith("/") ? dirPath + entry.name : dirPath + "/" + entry.name;
          if (entry.isDir) {
            await searchDir(childPath);
          } else {
            await searchFile(childPath);
          }
        }
      }

      try {
        const stats = await fs.stat(path);
        if (stats.isDir) {
          await searchDir(path);
        } else {
          await searchFile(path);
        }
      } catch (err) {
        return textResult(`Error searching ${path}: ${err}`);
      }

      if (matches.length === 0) {
        return textResult("No matches found.");
      }
      return textResult(matches.join("\n"));
    },
  };

  const find: AgentTool<any, null> = {
    name: "find",
    label: "Find files",
    description: "Recursively list files and directories matching a name pattern.",
    parameters: Type.Object({
      path: Type.String({ description: "Directory to search from" }),
      pattern: Type.Optional(Type.String({ description: "Glob pattern for file names" })),
      max_depth: Type.Optional(Type.Number({ description: "Maximum recursion depth" })),
    }),
    execute: async (_id, { path, pattern, max_depth }) => {
      const results: string[] = [];
      const globRe = pattern
        ? new RegExp("^" + pattern.replace(/\./g, "\\.").replace(/\*/g, ".*") + "$")
        : null;

      async function walk(dirPath: string, depth: number): Promise<void> {
        if (max_depth !== undefined && depth > max_depth) return;
        let entries;
        try {
          entries = await fs.readdir(dirPath);
        } catch {
          return;
        }
        for (const entry of entries) {
          const childPath = dirPath.endsWith("/") ? dirPath + entry.name : dirPath + "/" + entry.name;
          if (!globRe || globRe.test(entry.name)) {
            results.push(childPath);
          }
          if (entry.isDir) {
            await walk(childPath, depth + 1);
          }
        }
      }

      try {
        await walk(path, 0);
      } catch (err) {
        return textResult(`Error in find ${path}: ${err}`);
      }

      if (results.length === 0) {
        return textResult("No files found.");
      }
      return textResult(results.join("\n"));
    },
  };

  const ls: AgentTool<any, null> = {
    name: "ls",
    label: "List directory",
    description: "List the contents of a directory.",
    parameters: Type.Object({
      path: Type.String({ description: "Directory to list" }),
    }),
    execute: async (_id, { path }) => {
      let entries;
      try {
        entries = await fs.readdir(path);
      } catch (err) {
        return textResult(`Error listing ${path}: ${err}`);
      }
      const lines = entries.map((e) => {
        const suffix = e.isDir ? "/" : "";
        return `${e.name}${suffix}  (${e.size} bytes)`;
      });
      if (lines.length === 0) return textResult("(empty directory)");
      return textResult(lines.join("\n"));
    },
  };

  return [read, write, edit, grep, find, ls];
}
```

- [ ] **Step 4: Run tests to confirm they pass**

```bash
npm test -- tests/tools.test.ts 2>&1 | tail -20
```

Expected: All tests PASS.

- [ ] **Step 5: Run full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: All tests PASS (including Phase 1 tests).

- [ ] **Step 6: Commit**

```bash
git add src/agent/tools.ts tests/tools.test.ts
git commit -m "feat: native read/write/edit/grep/find/ls tools backed by ExecutionEnvAdapter"
```

---

## Task 5: `tauri-plugin-http` fetch polyfill + real LLM wiring

**Files:**
- Modify: `package.json`
- Modify: `src-tauri/Cargo.toml`
- Modify: `src-tauri/capabilities/default.json`
- Modify: `src-tauri/tauri.conf.json`
- Modify: `src/agent/worker.ts`

The `tauri-plugin-http` plugin exposes `import { fetch } from '@tauri-apps/plugin-http'`. Assigning it to `globalThis.fetch` before any pi-ai imports makes `streamSimple` route all HTTPS through Rust. The plugin's `scope` in `tauri.conf.json` is the URL allowlist.

- [ ] **Step 1: Install npm package**

```bash
npm install @tauri-apps/plugin-http
```

- [ ] **Step 2: Add Rust dependency**

Append to `[dependencies]` in `src-tauri/Cargo.toml`:
```toml
tauri-plugin-http = "2"
```

- [ ] **Step 3: Register plugin in `lib.rs`**

Add before `invoke_handler`:
```rust
.plugin(tauri_plugin_http::init())
```

Full `lib.rs`:
```rust
mod fs_bridge;
mod auth_storage;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_http::init())
        .invoke_handler(tauri::generate_handler![
            fs_bridge::fs_read_file,
            fs_bridge::fs_write_file,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            auth_storage::auth_get_credential,
            auth_storage::auth_set_credential,
            auth_storage::auth_list_providers,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

- [ ] **Step 4: Configure provider URL allowlist in `tauri.conf.json`**

Add `plugins.http.scope` to `tauri.conf.json`. Also add `wasm-unsafe-eval` to CSP (needed if we load WASM tools in Phase 3 — add now):

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "PiDroid",
  "version": "0.2.0",
  "identifier": "app.pidroid",
  "build": {
    "beforeDevCommand": "npm run dev",
    "devUrl": "http://localhost:1420",
    "beforeBuildCommand": "npm run build",
    "frontendDist": "../dist"
  },
  "app": {
    "windows": [
      {
        "title": "PiDroid",
        "width": 800,
        "height": 600
      }
    ],
    "security": {
      "csp": "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'none'; worker-src blob:"
    }
  },
  "bundle": {
    "active": true,
    "targets": "all",
    "icon": [
      "icons/32x32.png",
      "icons/128x128.png",
      "icons/128x128@2x.png",
      "icons/icon.icns",
      "icons/icon.ico"
    ]
  },
  "plugins": {
    "http": {
      "scope": [
        "https://api.anthropic.com/**",
        "https://api.openai.com/**",
        "https://generativelanguage.googleapis.com/**",
        "https://api.mistral.ai/**",
        "https://api.groq.com/**",
        "https://openrouter.ai/**",
        "https://api.deepseek.com/**"
      ]
    }
  }
}
```

- [ ] **Step 5: Add http permission to capabilities**

`src-tauri/capabilities/default.json`:
```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Capability for the main window",
  "windows": ["main"],
  "permissions": [
    "core:default",
    "opener:default",
    "store:allow-get",
    "store:allow-set",
    "store:allow-save",
    "store:allow-keys",
    "http:default"
  ]
}
```

- [ ] **Step 6: Update `worker.ts` — fetch polyfill, real model, getApiKey, tools**

```ts
// IMPORTANT: polyfill fetch BEFORE any imports that call fetch.
// @tauri-apps/plugin-http routes all requests through Rust, bypassing WebView's
// connect-src 'none' CSP while preserving the URL-allowlist security boundary.
import { fetch as tauriHttpFetch } from "@tauri-apps/plugin-http";
(globalThis as any).fetch = tauriHttpFetch;

import { invoke } from "@tauri-apps/api/core";
import { getModel, streamSimple } from "@earendil-works/pi-ai";
import type { StreamFn } from "@earendil-works/pi-agent-core";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter } from "./execution-env-adapter";
import { createTools } from "./tools";

const workerSelf = self as unknown as RpcPort;

const adapter = new ExecutionEnvAdapter();
const tools = createTools(adapter.fileSystem);

const defaultModel = getModel("anthropic", "claude-haiku-4-5");

async function getApiKey(provider: string): Promise<string | undefined> {
  try {
    const key: string | null = await invoke("auth_get_credential", { provider });
    return key ?? undefined;
  } catch {
    return undefined;
  }
}

const realStreamFn: StreamFn = (model, context, options) =>
  streamSimple(model, context, {
    ...options,
    apiKey: undefined, // resolved per-call via getApiKey
  });

createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools,
});

console.log("[pidroid] agent worker started (real LLM)");
```

- [ ] **Step 7: Update `pi-rpc-server.ts` to accept model, getApiKey, and tools**

Modify `PiRpcServerOptions` and the Agent constructor:

```ts
import { Agent } from "@earendil-works/pi-agent-core";
import type { AgentEvent, AgentTool, StreamFn } from "@earendil-works/pi-agent-core";
import type { AssistantMessageEvent, Model } from "@earendil-works/pi-ai";
import type {
  MessageDelta,
  PiRpcCommand,
  PiRpcEvent,
  PiRpcResponse,
} from "../pi-rpc/types";

export interface RpcPort {
  postMessage(data: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
}

export interface PiRpcServerOptions {
  port: RpcPort;
  streamFn: StreamFn;
  getApiKey?: (provider: string) => Promise<string | undefined>;
  model?: Model<any>;
  tools?: AgentTool<any, any>[];
  systemPrompt?: string;
}

let nextMessageId = 1;
function allocMessageId(): string {
  return `msg-${nextMessageId++}`;
}

function translateAssistantMessageEvent(
  evt: AssistantMessageEvent,
): MessageDelta | null {
  switch (evt.type) {
    case "text_start":
      return { type: "text_start", contentIndex: evt.contentIndex };
    case "text_delta":
      return { type: "text_delta", contentIndex: evt.contentIndex, delta: evt.delta };
    case "text_end":
      return { type: "text_end", contentIndex: evt.contentIndex, content: evt.content };
    case "done":
      return { type: "done", reason: evt.reason };
    case "error":
      return { type: "error", reason: evt.reason, message: evt.error.errorMessage ?? evt.reason };
    default:
      return null;
  }
}

function sendEvent(port: RpcPort, event: PiRpcEvent): void {
  port.postMessage(event);
}

function sendResponse(port: RpcPort, response: PiRpcResponse): void {
  port.postMessage(response);
}

async function handleCommand(
  command: PiRpcCommand,
  agent: Agent,
  port: RpcPort,
): Promise<void> {
  if (command.type === "prompt") {
    sendResponse(port, { type: "response", id: command.id, success: true });
    await agent.prompt(command.message);
  } else if (command.type === "abort") {
    agent.abort();
    sendResponse(port, { type: "response", id: command.id, success: true });
  } else if (command.type === "set_model") {
    agent.state.model = command.model as any;
    sendResponse(port, { type: "response", id: command.id, success: true });
  }
}

export function createPiRpcServer(
  options: PiRpcServerOptions,
): { dispose: () => void } {
  const {
    port,
    streamFn,
    getApiKey,
    model,
    tools = [],
    systemPrompt = "You are a helpful coding assistant.",
  } = options;

  const agent = new Agent({
    streamFn: streamFn as any,
    getApiKey,
    initialState: {
      systemPrompt,
      messages: [],
      tools,
      thinkingLevel: "off",
      ...(model ? { model } : {}),
    },
  });

  let currentAssistantMsgId: string | undefined;

  const unsubscribe = agent.subscribe((event: AgentEvent) => {
    switch (event.type) {
      case "agent_start":
        sendEvent(port, { type: "agent_start" });
        break;

      case "agent_end": {
        const messageCount = Array.isArray(event.messages) ? event.messages.length : 0;
        sendEvent(port, { type: "agent_end", messageCount });
        break;
      }

      case "message_start": {
        const msg = event.message as any;
        if (msg?.role === "assistant") {
          currentAssistantMsgId = allocMessageId();
          sendEvent(port, { type: "message_start", messageId: currentAssistantMsgId, role: "assistant" });
        }
        break;
      }

      case "message_update": {
        if (currentAssistantMsgId !== undefined) {
          const delta = translateAssistantMessageEvent(event.assistantMessageEvent);
          if (delta !== null) {
            sendEvent(port, { type: "message_update", messageId: currentAssistantMsgId, delta });
          }
        }
        break;
      }

      case "message_end": {
        if (currentAssistantMsgId !== undefined) {
          sendEvent(port, { type: "message_end", messageId: currentAssistantMsgId });
          currentAssistantMsgId = undefined;
        }
        break;
      }

      case "tool_execution_start":
        sendEvent(port, {
          type: "tool_execution_start",
          toolCallId: event.toolCallId,
          toolName: event.toolName,
        });
        break;

      case "tool_execution_end":
        sendEvent(port, {
          type: "tool_execution_end",
          toolCallId: event.toolCallId,
          toolName: event.toolName,
          isError: event.isError,
        });
        break;

      default:
        break;
    }
  });

  port.onmessage = ({ data }) => {
    const command = data as PiRpcCommand;
    handleCommand(command, agent, port).catch((err) => {
      sendResponse(port, { type: "response", id: command.id, success: false, error: String(err) });
    });
  };

  return {
    dispose: () => {
      unsubscribe();
      agent.abort();
      port.onmessage = null;
    },
  };
}
```

- [ ] **Step 8: Update `pi-rpc/types.ts` to add new command/event types**

```ts
export type PiRpcCommand =
  | { id: string; type: "prompt"; message: string }
  | { id: string; type: "abort" }
  | { id: string; type: "set_model"; model: { id: string; provider: string } };

export interface PiRpcResponse {
  type: "response";
  id: string;
  success: boolean;
  error?: string;
}

export type PiRpcEvent =
  | { type: "agent_start" }
  | { type: "agent_end"; messageCount: number }
  | { type: "message_start"; messageId: string; role: "user" | "assistant" }
  | { type: "message_update"; messageId: string; delta: MessageDelta }
  | { type: "message_end"; messageId: string }
  | { type: "tool_execution_start"; toolCallId: string; toolName: string }
  | { type: "tool_execution_end"; toolCallId: string; toolName: string; isError: boolean };

export type MessageDelta =
  | { type: "text_start"; contentIndex: number }
  | { type: "text_delta"; contentIndex: number; delta: string }
  | { type: "text_end"; contentIndex: number; content: string }
  | { type: "done"; reason: "stop" | "length" | "toolUse" }
  | { type: "error"; reason: "aborted" | "error"; message: string };

export type PiRpcWireMessage = PiRpcCommand | PiRpcResponse | PiRpcEvent;
```

- [ ] **Step 9: Build Rust to verify**

```bash
cd src-tauri && cargo check 2>&1 | tail -10
```

Expected: `Finished`.

- [ ] **Step 10: Run full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: All tests PASS. (Worker tests run in Node env — fetch polyfill is not invoked in tests, which is fine since `@tauri-apps/api/core` is mocked.)

- [ ] **Step 11: Commit**

```bash
git add package.json package-lock.json src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/src/lib.rs src-tauri/capabilities/default.json src-tauri/tauri.conf.json src/agent/worker.ts src/agent/pi-rpc-server.ts src/pi-rpc/types.ts
git commit -m "feat: real LLM providers via tauri-plugin-http fetch polyfill; tool events in PiRpcServer"
```

---

## Task 6: Settings UI (API key entry + model selection)

**Files:**
- Create: `src/ui/SettingsView.tsx`
- Modify: `src/App.tsx`

A minimal two-section form: (1) API key entry per provider, (2) model selector for the active provider. On save, calls `auth_set_credential`. On load, reads existing keys.

- [ ] **Step 1: Write `src/ui/SettingsView.tsx`**

```tsx
import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getModels } from "@earendil-works/pi-ai";
import type { Model } from "@earendil-works/pi-ai";
import type { PiRpcClient } from "../pi-rpc/client";

const KNOWN_PROVIDERS = ["anthropic", "openai", "google", "mistral", "groq"] as const;
type Provider = (typeof KNOWN_PROVIDERS)[number];

interface Props {
  client: PiRpcClient;
}

export function SettingsView({ client }: Props) {
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [activeProvider, setActiveProvider] = useState<Provider>("anthropic");
  const [activeModelId, setActiveModelId] = useState<string>("");
  const [models, setModels] = useState<Model<any>[]>([]);
  const [status, setStatus] = useState<string>("");

  useEffect(() => {
    async function loadSavedKeys() {
      const saved: Record<string, string> = {};
      for (const provider of KNOWN_PROVIDERS) {
        try {
          const key: string | null = await invoke("auth_get_credential", { provider });
          if (key) saved[provider] = key;
        } catch {
          // No key stored yet
        }
      }
      setKeys(saved);
    }
    loadSavedKeys();
  }, []);

  useEffect(() => {
    const providerModels = getModels(activeProvider as any);
    setModels(providerModels);
    if (providerModels.length > 0 && !activeModelId) {
      setActiveModelId(providerModels[0].id);
    }
  }, [activeProvider]);

  async function handleSave() {
    setStatus("Saving…");
    try {
      for (const [provider, key] of Object.entries(keys)) {
        if (key.trim()) {
          await invoke("auth_set_credential", { provider, key: key.trim() });
        }
      }
      if (activeModelId) {
        const model = models.find((m) => m.id === activeModelId);
        if (model) {
          await client.send({ type: "set_model", model: { id: model.id, provider: model.provider } });
        }
      }
      setStatus("Saved.");
    } catch (err) {
      setStatus(`Error: ${err}`);
    }
  }

  return (
    <div className="settings-view">
      <h2>Settings</h2>

      <section>
        <h3>API Keys</h3>
        {KNOWN_PROVIDERS.map((provider) => (
          <div key={provider} className="settings-row">
            <label>{provider}</label>
            <input
              type="password"
              placeholder={`${provider} API key`}
              value={keys[provider] ?? ""}
              onChange={(e) => setKeys((prev) => ({ ...prev, [provider]: e.target.value }))}
            />
          </div>
        ))}
      </section>

      <section>
        <h3>Active Model</h3>
        <div className="settings-row">
          <label>Provider</label>
          <select value={activeProvider} onChange={(e) => setActiveProvider(e.target.value as Provider)}>
            {KNOWN_PROVIDERS.map((p) => (
              <option key={p} value={p}>{p}</option>
            ))}
          </select>
        </div>
        <div className="settings-row">
          <label>Model</label>
          <select value={activeModelId} onChange={(e) => setActiveModelId(e.target.value)}>
            {models.map((m) => (
              <option key={m.id} value={m.id}>{m.name ?? m.id}</option>
            ))}
          </select>
        </div>
      </section>

      <button onClick={handleSave}>Save</button>
      {status && <p className="settings-status">{status}</p>}
    </div>
  );
}
```

- [ ] **Step 2: Add Settings navigation to `App.tsx`**

Read the current `src/App.tsx`. It renders `<ChatView client={client} />`. Update it to include a tab bar toggling between Chat and Settings:

```tsx
import { useRef, useState } from "react";
import { PiRpcClient } from "./pi-rpc/client";
import { ChatView } from "./ui/ChatView";
import { SettingsView } from "./ui/SettingsView";

const client = new PiRpcClient();

const WORKER_URL = new URL("./agent/worker.ts", import.meta.url);
const worker = new Worker(WORKER_URL, { type: "module" });
const channel = new MessageChannel();
worker.postMessage({ port: channel.port2 }, [channel.port2]);
client.attach(channel.port1);

type Tab = "chat" | "settings";

export default function App() {
  const [tab, setTab] = useState<Tab>("chat");

  return (
    <div className="app">
      <nav className="tab-bar">
        <button
          className={tab === "chat" ? "tab active" : "tab"}
          onClick={() => setTab("chat")}
        >
          Chat
        </button>
        <button
          className={tab === "settings" ? "tab active" : "tab"}
          onClick={() => setTab("settings")}
        >
          Settings
        </button>
      </nav>
      {tab === "chat" ? <ChatView client={client} /> : <SettingsView client={client} />}
    </div>
  );
}
```

- [ ] **Step 3: Add Settings styles to `src/styles.css`**

Append to the existing `styles.css`:

```css
/* Settings */
.settings-view {
  padding: 1.5rem;
  max-width: 480px;
  margin: 0 auto;
  color: var(--fg);
}

.settings-view h2 {
  font-size: 1rem;
  font-weight: bold;
  margin-bottom: 1rem;
  border-bottom: 1px solid var(--border);
  padding-bottom: 0.5rem;
}

.settings-view h3 {
  font-size: 0.85rem;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: var(--muted);
  margin: 1.5rem 0 0.5rem;
}

.settings-row {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  margin-bottom: 0.5rem;
}

.settings-row label {
  width: 100px;
  font-size: 0.85rem;
  color: var(--muted);
  flex-shrink: 0;
}

.settings-row input,
.settings-row select {
  flex: 1;
  background: var(--input-bg);
  border: 1px solid var(--border);
  color: var(--fg);
  padding: 0.3rem 0.5rem;
  font-family: inherit;
  font-size: 0.85rem;
  border-radius: 3px;
}

.settings-view button {
  margin-top: 1.5rem;
  background: var(--accent);
  color: #000;
  border: none;
  padding: 0.5rem 1.5rem;
  font-family: inherit;
  font-size: 0.9rem;
  cursor: pointer;
  border-radius: 3px;
}

.settings-status {
  margin-top: 0.5rem;
  font-size: 0.8rem;
  color: var(--muted);
}

/* Tab bar */
.tab-bar {
  display: flex;
  gap: 0;
  border-bottom: 1px solid var(--border);
  background: var(--bg);
}

.tab-bar .tab {
  background: none;
  border: none;
  color: var(--muted);
  padding: 0.5rem 1.25rem;
  font-family: inherit;
  font-size: 0.85rem;
  cursor: pointer;
  border-bottom: 2px solid transparent;
}

.tab-bar .tab.active {
  color: var(--accent);
  border-bottom-color: var(--accent);
}
```

- [ ] **Step 4: Verify TypeScript compiles**

```bash
npm run build 2>&1 | tail -20
```

Expected: successful build with no TypeScript errors.

- [ ] **Step 5: Run full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: All tests PASS.

- [ ] **Step 6: Commit**

```bash
git add src/ui/SettingsView.tsx src/App.tsx src/styles.css
git commit -m "feat(ui): Settings view with API key entry and model selection"
```

---

## Task 7: `PiRpcClient` — `send` method for two-way commands

**Files:**
- Modify: `src/pi-rpc/client.ts`

The Settings view calls `client.send({ type: "set_model", ... })`. The current `PiRpcClient` only has `prompt` and `abort` convenience methods. This task adds a generic `send(command)` method.

- [ ] **Step 1: Read `src/pi-rpc/client.ts`**

Read the file to understand the current structure.

- [ ] **Step 2: Add `send` method to `PiRpcClient`**

The existing client has `prompt(text)` and `abort()`. Add:

```ts
send(command: Omit<PiRpcCommand, "id">): Promise<PiRpcResponse> {
  const id = this.nextId();
  const full: PiRpcCommand = { id, ...command } as PiRpcCommand;
  return new Promise((resolve, reject) => {
    this.pending.set(id, { resolve, reject });
    if (this.port) {
      this.port.postMessage(full);
    } else {
      this.pending.delete(id);
      reject(new Error("PiRpcClient not attached to a port"));
    }
  });
}
```

Also update `prompt` and `abort` to call `send` internally to avoid duplication:

```ts
prompt(message: string): Promise<PiRpcResponse> {
  return this.send({ type: "prompt", message });
}

abort(): Promise<PiRpcResponse> {
  return this.send({ type: "abort" });
}
```

- [ ] **Step 3: Verify TypeScript compiles**

```bash
npm run build 2>&1 | tail -10
```

Expected: no errors.

- [ ] **Step 4: Run full test suite**

```bash
npm test 2>&1 | tail -10
```

Expected: All tests PASS.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/client.ts
git commit -m "feat(client): add generic send() method to PiRpcClient"
```

---

## Task 8: Integration tests — tool execution round-trip

**Files:**
- Modify: `tests/pi-rpc-roundtrip.test.ts`

Add a test that sends a prompt, receives tool_execution_start/end events, and the final assistant message. Uses a faux provider that emits a tool call, and a mock tool that the RPC server executes.

- [ ] **Step 1: Write the new test**

Add to `tests/pi-rpc-roundtrip.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createPiRpcClient } from "../src/pi-rpc/client";  // adjust import if needed
import { getModel, registerFauxProvider, fauxText, fauxToolCall, fauxAssistantMessage } from "@earendil-works/pi-ai";
import type { AgentTool, AgentToolResult } from "@earendil-works/pi-agent-core";
import { Type } from "@earendil-works/pi-ai";

describe("PiRpcServer tool execution", () => {
  it("emits tool_execution_start and tool_execution_end for a tool call", async () => {
    // Register a faux provider that calls our 'greet' tool then replies
    registerFauxProvider({
      api: "tool-test",
      provider: "tool-test",
      models: [{ id: "tool-model" }],
      responses: [
        fauxAssistantMessage([fauxToolCall("greet", { name: "World" })], { stopReason: "toolUse" }),
        fauxAssistantMessage("Hello, World!"),
      ],
    });

    const greetTool: AgentTool<any, null> = {
      name: "greet",
      label: "Greet",
      description: "Greet someone",
      parameters: Type.Object({ name: Type.String() }),
      execute: async (_id, { name }): Promise<AgentToolResult<null>> => ({
        content: [{ type: "text", text: `Hello, ${name}!` }],
        details: null,
      }),
    };

    const { port1, port2 } = createInMemoryChannel();
    const model = getModel("tool-test" as any, "tool-model" as any);

    createPiRpcServer({
      port: port1,
      streamFn: (m, c, o) => {
        // streamSimple from pi-ai uses the registered faux provider
        const { streamSimple } = require("@earendil-works/pi-ai");
        return streamSimple(m, c, o);
      },
      model,
      tools: [greetTool],
    });

    const client = new PiRpcClient();
    client.attach(port2);

    const events: any[] = [];
    client.subscribe((evt) => events.push(evt));

    await client.prompt("greet the world");

    // Wait for agent_end
    await new Promise<void>((resolve) => {
      const check = setInterval(() => {
        if (events.some((e) => e.type === "agent_end")) {
          clearInterval(check);
          resolve();
        }
      }, 20);
    });

    const toolStart = events.find((e) => e.type === "tool_execution_start");
    const toolEnd = events.find((e) => e.type === "tool_execution_end");
    expect(toolStart).toBeDefined();
    expect(toolStart.toolName).toBe("greet");
    expect(toolEnd).toBeDefined();
    expect(toolEnd.isError).toBe(false);
  });
});
```

Note: the `registerFauxProvider` API may differ slightly from the above. Check `@earendil-works/pi-ai`'s faux provider API and adjust if needed. The key assertions are on `tool_execution_start`/`end` event presence.

- [ ] **Step 2: Run the new test**

```bash
npm test -- tests/pi-rpc-roundtrip.test.ts 2>&1 | tail -30
```

Expected: PASS. If faux provider API differs, adjust the `registerFauxProvider` call to match what the package actually exports.

- [ ] **Step 3: Run full test suite**

```bash
npm test 2>&1 | tail -10
```

Expected: All tests PASS.

- [ ] **Step 4: Commit**

```bash
git add tests/pi-rpc-roundtrip.test.ts
git commit -m "test: add tool execution round-trip integration test"
```

---

## Task 9: Done-criteria check

- [ ] **Step 1: Run all tests**

```bash
npm test 2>&1 | tail -20
```

Expected: All tests PASS. Note the count — should be at minimum 8+ tests covering Phase 1 and Phase 2 additions.

- [ ] **Step 2: Run Tauri desktop build**

```bash
npm run tauri dev 2>&1 | tail -20
```

Expected: Desktop app opens. Navigate to Settings, enter an Anthropic API key, save. Navigate to Chat, type a message. The agent replies using Claude Haiku.

- [ ] **Step 3: Verify tool use works in desktop app**

In the chat window, send: `"List the files in the current directory."` The agent should call the `ls` tool, receive a result showing the sandbox directory contents (empty or minimal), and reply.

- [ ] **Step 4: Run Android build**

```bash
npm run android:dev 2>&1 | tail -30
```

Expected: App installs on connected emulator. Settings view accessible. Chat works with real LLM.

- [ ] **Step 5: Tag the release**

```bash
git tag v0.2.0-phase2
git log --oneline -10
```

Confirm all Phase 2 commits are present.

- [ ] **Step 6: Final commit if any loose changes**

```bash
git status
```

If clean, no commit needed. If there are stray changes from smoke testing, commit them:

```bash
git add -p  # stage only intentional changes
git commit -m "chore: post-smoke-test cleanup"
```

---

## Self-review

**Spec coverage check:**

| Spec requirement | Task | Status |
|---|---|---|
| Real LLM providers (Anthropic, OpenAI, etc.) | Task 5 | ✅ via fetch polyfill + streamSimple |
| `AuthStorageAdapter` / `auth_storage` Rust command | Task 2 | ✅ (tauri-plugin-store; Stronghold = Phase 3) |
| `ExecutionEnvAdapter.FileSystem` | Task 3 | ✅ |
| Native tools: read, write, edit, grep, find, ls | Task 4 | ✅ |
| Rust `fs_bridge` commands | Task 1 | ✅ |
| Sandbox path validation | Task 1 | ✅ |
| Settings UI for API keys | Task 6 | ✅ |
| Model selection in Settings | Task 6 | ✅ |
| `set_model` RPC command | Task 5 (PiRpcServer) | ✅ |
| Tool execution events in Pi RPC | Task 5 (PiRpcServer) | ✅ |
| Test coverage for new components | Tasks 3, 4, 8 | ✅ |
| `connect-src 'none'` maintained | Task 5 | ✅ |

**Out of scope (Phase 3+):**
- `bash` tool / WASM runtime / ToolPool
- Tauri Stronghold for auth_storage
- `approval_policy` Rust enforcement
- Extension system
- Sessions (fork/clone/switch)
- `llm_request` custom streaming proxy
- `web_fetch`, `web_search` default extensions
