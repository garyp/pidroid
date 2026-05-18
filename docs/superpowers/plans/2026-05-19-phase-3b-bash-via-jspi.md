# Phase 3b: bash tool + WASM ToolPool via JSPI — Implementation Plan (refresh)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use `- [ ]` checkboxes for tracking.

> **Supersedes:** `2026-05-17-pidroid-phase-3b-bash-and-wasm.md` (SAB-based; permanently incompatible with Android WebView per the JSPI decision doc).

**Goal:** Make `bashOps.exec` actually work. Replace the Phase 3a stub at `src/agent/execution-env-adapter.ts:134-138` with a real path: a `ToolPool` of 4 reusable Web Workers, each able to instantiate a cached `WebAssembly.Module` against the `browser_wasi_shim` WASI host, with WASI filesystem imports wrapped via JSPI `Suspending` so synchronous WASM calls suspend into async Tauri `fs_bridge` invokes. The agent gets a real bash that pipes `ls`, `cat`, `grep`, `find`, `diff` over the existing sandboxed FS. Pi RPC grows `bash`, `abort_bash`, `get_commands`. `permission-gate` adds `bash` to `GATED_TOOLS`.

**Architecture:** `BashToolEnv` lives in the Agent Worker. At boot it probes `typeof WebAssembly.promising`; if missing → `degraded = true` and `bashOps.exec` throws an actionable error. If present, it calls `invoke("asset_serving", { name })` for each allowlisted `.wasm`, compiles to `WebAssembly.Module`, caches it. `ToolPool` owns 4 `tool-worker` instances. Each Tool Worker imports `@bjorn3/browser_wasi_shim`, receives `Run` messages, instantiates a fresh WASI instance per invocation with a custom import-object whose fs syscalls are wrapped in `WebAssembly.Suspending(asyncTauriInvoke)`. `_start` is wrapped in `WebAssembly.promising` so JS can `await` it. The WASM thinks it's making sync calls; JSPI suspends/resumes around the async Tauri round-trip transparently. `/tmp` uses `browser_wasi_shim`'s in-memory `MemFS` (no bridging needed). `/work` is the Tauri-sandboxed `app_data_dir` (project files live there per Architecture B).

**Tech Stack:** `@bjorn3/browser_wasi_shim` ^0.4.1, Web Workers + ES modules, JSPI v3 (`WebAssembly.promising` / `WebAssembly.Suspending`), Tauri 2.x resource bundling, Vitest, Cargo test.

**WASM binary sourcing:** The five `.wasm` files (`wash`, `coreutils`, `findutils`, `diffutils`, `ripgrep`) are NOT in the repo (10-15 MB binary; gitignored). The build expects them at `src-tauri/resources/wasm/`. Without them the bash tool runs only the test fixture (`tiny-exit.wasm`). README inside `src-tauri/resources/wasm/` documents sourcing (uutils-rs WASI release, jswasi/wash release, ripgrep WASI build).

---

## What carries forward from the superseded plan (decision-doc §"Pieces that carry forward")

- `ToolPool` shape (4 workers, `run` / `abort` API)
- `BashToolEnv` shape (WASM module cache, degraded flag, JSPI probe)
- `asset_serving` Rust command with hard-coded allowlist
- WASM bundle layout (`src-tauri/resources/wasm/`, gitignored)
- Resource limits: 256MB heap cap via `WebAssembly.Memory({ initial: 16, maximum: 4096 })`, 5-min timeout via `setTimeout` + `worker.terminate()`
- Pi RPC commands: `bash`, `abort_bash`, `get_commands`
- `permission-gate.GATED_TOOLS` adds `"bash"`

## What's dropped (replaced by JSPI)

- `SharedArrayBuffer` + `Atomics.wait` sync-bridge
- `crossOriginIsolated` detection + COOP/COEP headers (caused Android Tauri crash — see decision doc + commit `fcea1ca`)
- `FsRequest` postMessage protocol between Tool Worker and Agent Worker

## Key design decisions (resolved during planning)

1. **JSPI detection at boot, fail-fast at exec.** `BashToolEnv.initialize()` checks `typeof WebAssembly.promising === "function"`. If false, `degraded = true`. `bashOps.exec` throws `"bash unavailable: JSPI not supported in this WebView (Chromium 137+ required)"`. The agent surfaces this as a tool-result error.

2. **Per-invocation WASI instance, reused Worker.** Each `ToolPool.run()` instantiates a fresh `WebAssembly.Instance` inside an existing Worker. Cheap because the Module is pre-compiled and cached. The Worker outlives many runs.

3. **fs syscall wrapping.** `browser_wasi_shim`'s `getImportObject()` returns a frozen object; we wrap it post-construction. Each fs-shaped import (`fd_read`, `fd_write`, `path_open`, `fd_close`, etc. — ~20 syscalls) gets replaced with `new WebAssembly.Suspending(asyncImpl)` where `asyncImpl` calls Tauri `invoke("fs_*", ...)`. Non-fs imports (`environ_get`, `clock_time_get`, etc.) pass through unchanged.

4. **`/tmp` is MemFS, `/work` is Tauri.** Two preopens. MemFS doesn't need JSPI suspension (it's already sync). Only the `/work` directory's fs requests bridge through JSPI to Tauri.

5. **abort = worker.terminate.** ToolPool tracks runs by `runId`; abort terminates the worker and spawns a replacement. The terminated invocation rejects with `{ exitCode: null, killed: "aborted" }`.

6. **Approval at spawn only.** `permission-gate` prompts once when the agent calls `bash`. Inside the bash invocation, fs writes still trip Rust's dangerous-path enforcement in `fs_bridge` (extensions dir, settings.json, Stronghold) — but innocuous writes to `/work/foo.txt` don't double-prompt.

7. **`asset_serving` returns `Vec<u8>` over IPC.** Allowlist: `wash.wasm`, `coreutils.wasm`, `findutils.wasm`, `diffutils.wasm`, `ripgrep.wasm`, `tiny-exit.wasm`. Reads via `tauri::Manager::path().resolve(..., Resource)`.

8. **CSP already allows `wasm-unsafe-eval`.** `tauri.conf.json:30` already has it. No CSP change needed for WASM execution. We still need `bundle.resources` to include `resources/wasm/*.wasm`.

9. **WebAssembly.Memory is created by the Worker, not the host.** Each instantiation allocates `new WebAssembly.Memory({ initial: 16, maximum: 4096 })` and passes it via WASI's import object. The 256MB cap is enforced by the WASM runtime — exceeding it throws inside the Worker, which we catch and report as crashed.

10. **Tests use a real `tiny-exit.wasm`** (checked into `src-tauri/resources/wasm/tiny-exit.wasm`, ~100 bytes, WAT source committed alongside for future recompilation). Production binaries gitignored. End-to-end JSPI integration is verified against this fixture even without the real binaries.

---

## File structure

```
pidroid/
├── package.json                                          # MODIFY: add @bjorn3/browser_wasi_shim
├── .gitignore                                            # MODIFY: src-tauri/resources/wasm/*.wasm but allow tiny-exit + README + .gitkeep
├── src/
│   ├── agent/
│   │   ├── bash-tool-env.ts                              # NEW: WASM module cache + JSPI detection
│   │   ├── tool-pool.ts                                  # NEW: Worker pool, abort, timeout
│   │   ├── tool-pool-protocol.ts                         # NEW: shared types between agent and tool worker
│   │   ├── wasi-fs-tauri.ts                              # NEW: build JSPI-wrapped Tauri-backed WASI fs imports
│   │   ├── execution-env-adapter.ts                      # MODIFY: bashOps.exec routes to ToolPool
│   │   ├── pi-rpc-server.ts                              # MODIFY: bash / abort_bash / get_commands handlers
│   │   └── worker.ts                                     # MODIFY: instantiate BashToolEnv + ToolPool at boot
│   ├── tool-worker/
│   │   └── entry.ts                                      # NEW: Worker entry point
│   ├── extensions-default/
│   │   └── permission-gate.ts                            # MODIFY: GATED_TOOLS += "bash"
│   └── pi-rpc/
│       ├── types.ts                                      # MODIFY: 3 new commands; runId field on tool_execution_start (additive)
│       └── client.ts                                     # MODIFY: sendBash / sendAbortBash / sendGetCommands
├── src-tauri/
│   ├── tauri.conf.json                                   # MODIFY: bundle.resources += "resources/wasm/*"
│   ├── resources/
│   │   └── wasm/                                         # NEW dir
│   │       ├── .gitkeep
│   │       ├── README.md                                 # NEW: sourcing instructions
│   │       ├── tiny-exit.wasm                            # NEW: checked-in test fixture (~100 bytes)
│   │       └── tiny-exit.wat                             # NEW: WAT source for the fixture
│   └── src/
│       ├── asset_serving.rs                              # NEW
│       └── lib.rs                                        # MODIFY: register asset_serving
└── tests/
    ├── bash-tool-env.test.ts                             # NEW
    ├── tool-pool.test.ts                                 # NEW
    ├── tool-pool-abort.test.ts                           # NEW
    ├── wasi-fs-tauri.test.ts                             # NEW
    ├── execution-env-adapter.test.ts                     # MODIFY: bashOps round-trip
    └── permission-gate.test.ts                           # MODIFY: bash gate test
```

---

## Task 1: Foundations — Rust `asset_serving` + npm dep + Tauri config

**Files:**
- Create: `src-tauri/src/asset_serving.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/tauri.conf.json`
- Modify: `package.json`
- Modify: `.gitignore`
- Create: `src-tauri/resources/wasm/.gitkeep`
- Create: `src-tauri/resources/wasm/README.md`
- Create: `src-tauri/resources/wasm/tiny-exit.wat` (and compile to `tiny-exit.wasm` — committed)
- Modify: `tests/e2e/fixtures/tauri-mock.ts` — add `asset_serving` mock returning empty Uint8Array for unknown names + tiny WASM bytes for "tiny-exit.wasm"

### Step 1: Add Rust `asset_serving` command

`src-tauri/src/asset_serving.rs`:

```rust
//! asset_serving: read bundled WASM/asset files by allowlisted name and
//! return raw bytes over IPC. Used by BashToolEnv to load WASM modules
//! without granting JS direct filesystem access.

use tauri::{AppHandle, Manager};

const ALLOWED: &[&str] = &[
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
    "tiny-exit.wasm",
];

#[tauri::command]
pub async fn asset_serving(app: AppHandle, name: String) -> Result<Vec<u8>, String> {
    if !ALLOWED.contains(&name.as_str()) {
        return Err(format!("asset_serving: name not allowlisted: {name}"));
    }
    let path = app
        .path()
        .resolve(
            &format!("resources/wasm/{name}"),
            tauri::path::BaseDirectory::Resource,
        )
        .map_err(|e| format!("asset_serving: cannot resolve {name}: {e}"))?;
    std::fs::read(&path)
        .map_err(|e| format!("asset_serving: failed to read {name} from {}: {e}", path.display()))
}
```

In `src-tauri/src/lib.rs` add `mod asset_serving;` and append `asset_serving::asset_serving,` to the `tauri::generate_handler!` macro (after the existing `llm_request::llm_set_active_provider,` line).

### Step 2: Cargo test

Add a unit test inside `src-tauri/src/asset_serving.rs` covering: allowlist rejection. (The happy path needs `AppHandle` which is fiddly in tests; an integration test would need a Tauri test harness — skip for now and rely on the e2e mock.)

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_constant_is_what_we_expect() {
        // Tripwire: if the allowlist changes accidentally, this test fires
        // and the developer must confirm the change.
        assert_eq!(ALLOWED.len(), 6);
        assert!(ALLOWED.contains(&"tiny-exit.wasm"));
        assert!(ALLOWED.contains(&"wash.wasm"));
    }
}
```

Run `cargo test --manifest-path src-tauri/Cargo.toml` → PASS.

### Step 3: tauri.conf.json bundle.resources

Modify `"resources": ["resources/models.json"]` to:

```json
"resources": ["resources/models.json", "resources/wasm/*"]
```

### Step 4: Capability for the new command

`src-tauri/capabilities/default.json` already has a `permissions` array. The Tauri 2 invoke capability for custom commands needs no explicit permission — they're allow-listed by virtue of being registered. **Verify by reading `default.json` after Step 1.** If the file shows an explicit `core:default` permission, no change needed.

### Step 5: npm dependency

```bash
npm install @bjorn3/browser_wasi_shim@^0.4.1
```

Commit the `package.json` + `package-lock.json` changes.

### Step 6: .gitignore

Append:

```
# Phase 3b WASM bundle — sourced externally, large binaries.
src-tauri/resources/wasm/*.wasm
!src-tauri/resources/wasm/tiny-exit.wasm
```

### Step 7: tiny-exit.wasm fixture

`src-tauri/resources/wasm/tiny-exit.wat`:

```wat
(module
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (func (export "_start")
    i32.const 0
    call $proc_exit
  )
  (memory (export "memory") 1))
```

Compile via `wat2wasm` (use the system binary if present, else have the implementer use an online wat2wasm and commit the bytes). Commit both the `.wat` source and the `.wasm` binary.

### Step 8: e2e mock

In `tests/e2e/fixtures/tauri-mock.ts`, add an `asset_serving` case. For `tiny-exit.wasm`, return a small Uint8Array containing the bytes of the fixture (read from disk in `addInitScript` is tricky — use a hardcoded Uint8Array literal of the ~50 bytes, OR have the mock return an empty array and let the test skip if running against the mock).

Simplest: the mock returns an empty `Uint8Array` for `asset_serving` calls; the bash-tool-env test that actually exercises WASM uses a vitest unit test (not e2e) that calls the real `BashToolEnv.initialize` with a real `Uint8Array` of the fixture.

### Step 9: README for WASM bundle

`src-tauri/resources/wasm/README.md`:

```markdown
# Phase 3b WASM bundle

This directory holds the WASI-compiled shell utilities the `bash` tool
uses at runtime. The five production binaries are sourced externally
(10-15 MB total, binary, gitignored). Only the tiny test fixture
(`tiny-exit.wasm`, ~100 bytes) is checked in.

## Required files (sourced externally)

| File | Purpose | Source |
|---|---|---|
| `wash.wasm` | POSIX-ish shell that drives `coreutils`/etc. | https://github.com/jswasi/wash/releases |
| `coreutils.wasm` | `ls`, `cat`, `cp`, `mv`, `rm`, ... (multicall) | https://github.com/uutils/coreutils/releases (WASI build) |
| `findutils.wasm` | `find`, `xargs`, `locate` (multicall) | https://github.com/uutils/findutils releases |
| `diffutils.wasm` | `diff`, `cmp`, `sdiff` (multicall) | https://github.com/uutils/diffutils releases |
| `ripgrep.wasm` | `rg` for fast grep | https://github.com/BurntSushi/ripgrep — WASI build (custom; see issue tracker) |

Drop them into this directory. They're automatically bundled into the
APK/desktop binary via `src-tauri/tauri.conf.json`'s `bundle.resources`.

## Test fixture

`tiny-exit.wasm` (committed) is a 50-byte WASI module that calls
`proc_exit(0)` immediately. Used by `tests/bash-tool-env.test.ts` and
`tests/tool-pool.test.ts` to exercise the JSPI integration end-to-end
without depending on the production binaries.

Source: `tiny-exit.wat` (same dir). Recompile via `wat2wasm`.
```

### Step 10: Verify

```bash
npm run build           # typecheck + vite build — succeeds even without external WASMs
cargo build --manifest-path src-tauri/Cargo.toml
npx vitest run          # unit suite unchanged
```

### Step 11: Commit

`feat(phase-3b/T1): foundations — asset_serving, WASM bundle layout, browser_wasi_shim dep`

---

## Task 2: BashToolEnv — JSPI detection + WASM module cache

**Files:**
- Create: `src/agent/bash-tool-env.ts`
- Create: `tests/bash-tool-env.test.ts`

### Step 1: Failing test (TDD)

```typescript
// tests/bash-tool-env.test.ts
import { describe, expect, it, vi, beforeEach } from "vitest";
import { BashToolEnv, type AssetServingInvoke } from "../src/agent/bash-tool-env";

const TINY_EXIT_BYTES = new Uint8Array([/* 50 bytes from disk */]);

describe("BashToolEnv", () => {
  let originalPromising: any;

  beforeEach(() => {
    originalPromising = (WebAssembly as any).promising;
  });

  afterEach(() => {
    (WebAssembly as any).promising = originalPromising;
  });

  it("is degraded if JSPI is unavailable", async () => {
    (WebAssembly as any).promising = undefined;
    const invoke: AssetServingInvoke = vi.fn();
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    expect(env.degraded).toBe(true);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("compiles and caches WASM modules when JSPI is present", async () => {
    (WebAssembly as any).promising = (fn: Function) => fn;
    const invoke = vi.fn().mockResolvedValue(TINY_EXIT_BYTES);
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    expect(env.degraded).toBe(false);
    expect(env.getModule("tiny-exit.wasm")).toBeInstanceOf(WebAssembly.Module);
    expect(invoke).toHaveBeenCalledWith("asset_serving", { name: "tiny-exit.wasm" });
  });

  it("returns undefined for missing assets without throwing", async () => {
    (WebAssembly as any).promising = (fn: Function) => fn;
    const invoke = vi.fn().mockRejectedValue(new Error("asset_serving: file not found"));
    const env = new BashToolEnv(invoke);
    await env.initialize(["tiny-exit.wasm"]);
    // Per fail-fast principle: missing assets should mark the env as degraded for that asset.
    expect(env.getModule("tiny-exit.wasm")).toBeUndefined();
  });
});
```

Run → FAIL (module not found).

### Step 2: Implement BashToolEnv

```typescript
// src/agent/bash-tool-env.ts
export type AssetServingInvoke = (cmd: "asset_serving", args: { name: string }) => Promise<Uint8Array>;

/**
 * BashToolEnv — Phase 3b WASM module cache + JSPI capability check.
 *
 * Owned by the Agent Worker. Probes JSPI at boot; if unavailable, sets
 * `degraded` and BashOperations.exec throws an actionable error. If JSPI
 * is present, loads each allowlisted WASM via the Tauri `asset_serving`
 * command, compiles into a WebAssembly.Module, caches by name. Tool
 * Workers receive these cached modules in their `Run` message.
 */
export class BashToolEnv {
  private readonly modules = new Map<string, WebAssembly.Module>();
  degraded = false;

  constructor(private readonly invoke: AssetServingInvoke) {}

  async initialize(names: readonly string[]): Promise<void> {
    if (typeof (WebAssembly as { promising?: unknown }).promising !== "function") {
      this.degraded = true;
      return;
    }
    for (const name of names) {
      try {
        const bytes = await this.invoke("asset_serving", { name });
        const module = await WebAssembly.compile(bytes);
        this.modules.set(name, module);
      } catch (err) {
        console.warn(`[BashToolEnv] failed to load ${name}: ${(err as Error).message}`);
        // Missing one binary doesn't disable the whole env; bashOps.exec
        // will surface a specific error only when an attempt to use that
        // binary is made.
      }
    }
  }

  getModule(name: string): WebAssembly.Module | undefined {
    return this.modules.get(name);
  }
}
```

### Step 3: Run tests — expect pass

`npx vitest run tests/bash-tool-env.test.ts`

(For the TINY_EXIT_BYTES literal, read the actual bytes from `src-tauri/resources/wasm/tiny-exit.wasm` and inline them. Or have the test load via Node `fs.readFileSync` since unit tests run in Node env.)

### Step 4: Commit

`feat(phase-3b/T2): BashToolEnv with JSPI detection and WASM module cache`

---

## Task 3: ToolPool — Worker pool with abort + timeout

**Files:**
- Create: `src/agent/tool-pool.ts`
- Create: `src/agent/tool-pool-protocol.ts`
- Create: `src/tool-worker/entry.ts` (minimal — just echo Run/Done for now; real WASI integration is Task 4)
- Create: `tests/tool-pool.test.ts`
- Create: `tests/tool-pool-abort.test.ts`

### Step 1: Protocol types

```typescript
// src/agent/tool-pool-protocol.ts

export interface ToolRunRequest {
  type: "run";
  runId: string;
  module: WebAssembly.Module;
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  stdin: Uint8Array;
  cwd: string;
  // Preopens map: virtual path → "memfs" | "tauri".
  preopens: Readonly<Record<string, "memfs" | "tauri">>;
}

export type ToolWorkerMessage =
  | { type: "stdout"; runId: string; chunk: Uint8Array }
  | { type: "stderr"; runId: string; chunk: Uint8Array }
  | { type: "done"; runId: string; exitCode: number }
  | { type: "crashed"; runId: string; error: string };

export interface ToolRunResult {
  stdout: Uint8Array;
  stderr: Uint8Array;
  exitCode: number | null;
  killed?: "timeout" | "aborted";
}
```

### Step 2: ToolPool implementation

`src/agent/tool-pool.ts`:

```typescript
import type { ToolRunRequest, ToolWorkerMessage, ToolRunResult } from "./tool-pool-protocol";

const POOL_SIZE = 4;
const TIMEOUT_MS = 5 * 60 * 1000;

type PendingRun = {
  runId: string;
  workerSlot: number;
  resolve: (r: ToolRunResult) => void;
  reject: (err: Error) => void;
  stdoutChunks: Uint8Array[];
  stderrChunks: Uint8Array[];
  timeoutHandle: ReturnType<typeof setTimeout>;
};

export class ToolPool {
  private readonly workers: (Worker | null)[] = new Array(POOL_SIZE).fill(null);
  private readonly slotInUse = new Array(POOL_SIZE).fill(false);
  private readonly pending = new Map<string, PendingRun>();
  private nextRunId = 1;

  private spawn(slot: number): Worker {
    const w = new Worker(new URL("../tool-worker/entry.ts", import.meta.url), { type: "module" });
    w.onmessage = (ev) => this.handleMessage(ev.data as ToolWorkerMessage);
    w.onerror = (ev) => console.error("[ToolPool] worker error:", ev.message);
    this.workers[slot] = w;
    return w;
  }

  private acquireSlot(): number {
    const idx = this.slotInUse.findIndex((b) => !b);
    if (idx < 0) throw new Error("ToolPool: no free slots");
    this.slotInUse[idx] = true;
    if (!this.workers[idx]) this.spawn(idx);
    return idx;
  }

  async run(opts: Omit<ToolRunRequest, "type" | "runId">): Promise<{ runId: string; result: Promise<ToolRunResult> }> {
    const runId = `run-${this.nextRunId++}`;
    const slot = this.acquireSlot();
    const w = this.workers[slot]!;

    const result = new Promise<ToolRunResult>((resolve, reject) => {
      const entry: PendingRun = {
        runId,
        workerSlot: slot,
        resolve,
        reject,
        stdoutChunks: [],
        stderrChunks: [],
        timeoutHandle: setTimeout(() => this.killByTimeout(runId), TIMEOUT_MS),
      };
      this.pending.set(runId, entry);
    });

    w.postMessage({ type: "run", runId, ...opts } satisfies ToolRunRequest);
    return { runId, result };
  }

  abort(runId: string): boolean {
    const entry = this.pending.get(runId);
    if (!entry) return false;
    clearTimeout(entry.timeoutHandle);
    const w = this.workers[entry.workerSlot];
    if (w) {
      w.terminate();
      this.workers[entry.workerSlot] = null;
    }
    this.slotInUse[entry.workerSlot] = false;
    entry.resolve({
      stdout: concat(entry.stdoutChunks),
      stderr: concat(entry.stderrChunks),
      exitCode: null,
      killed: "aborted",
    });
    this.pending.delete(runId);
    return true;
  }

  private killByTimeout(runId: string): void {
    const entry = this.pending.get(runId);
    if (!entry) return;
    const w = this.workers[entry.workerSlot];
    if (w) {
      w.terminate();
      this.workers[entry.workerSlot] = null;
    }
    this.slotInUse[entry.workerSlot] = false;
    entry.resolve({
      stdout: concat(entry.stdoutChunks),
      stderr: concat(entry.stderrChunks),
      exitCode: null,
      killed: "timeout",
    });
    this.pending.delete(runId);
  }

  private handleMessage(msg: ToolWorkerMessage): void {
    const entry = this.pending.get(msg.runId);
    if (!entry) return;
    switch (msg.type) {
      case "stdout": entry.stdoutChunks.push(msg.chunk); break;
      case "stderr": entry.stderrChunks.push(msg.chunk); break;
      case "done": {
        clearTimeout(entry.timeoutHandle);
        this.slotInUse[entry.workerSlot] = false;
        entry.resolve({
          stdout: concat(entry.stdoutChunks),
          stderr: concat(entry.stderrChunks),
          exitCode: msg.exitCode,
        });
        this.pending.delete(msg.runId);
        break;
      }
      case "crashed": {
        clearTimeout(entry.timeoutHandle);
        // Kill the worker so a clean replacement is spawned on next acquire.
        const w = this.workers[entry.workerSlot];
        if (w) { w.terminate(); this.workers[entry.workerSlot] = null; }
        this.slotInUse[entry.workerSlot] = false;
        entry.reject(new Error(`Tool worker crashed: ${msg.error}`));
        this.pending.delete(msg.runId);
        break;
      }
    }
  }
}

function concat(chunks: readonly Uint8Array[]): Uint8Array {
  let total = 0;
  for (const c of chunks) total += c.byteLength;
  const out = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) { out.set(c, off); off += c.byteLength; }
  return out;
}
```

### Step 3: Minimal Tool Worker entry (echo Run → Done, no WASI yet)

`src/tool-worker/entry.ts`:

```typescript
// Phase 3b Tool Worker entry — Task 3 ships a minimal version that
// acknowledges Run by immediately posting Done with exitCode=0. Task 4
// replaces the body of `handleRun` with the real WASI + JSPI loop.

import type { ToolRunRequest, ToolWorkerMessage } from "../agent/tool-pool-protocol";

self.onmessage = async (ev) => {
  const msg = ev.data as ToolRunRequest;
  if (msg.type !== "run") return;
  // TODO(phase-3b/T4): instantiate browser_wasi_shim WASI, wrap fs imports
  // with WebAssembly.Suspending, build instance from msg.module, call _start.
  (self as any).postMessage({ type: "done", runId: msg.runId, exitCode: 0 } satisfies ToolWorkerMessage);
};
```

### Step 4: Tests

`tests/tool-pool.test.ts`:

```typescript
import { describe, expect, it, vi } from "vitest";
import { ToolPool } from "../src/agent/tool-pool";

describe("ToolPool", () => {
  // The pool spawns real Workers. In vitest's Node env, Worker is a
  // happy-dom shim — we may need to mock the URL ctor or run these
  // tests in jsdom env. Verify config; the implementer may need to
  // adjust vitest.config.ts's environment for this file.

  it("runs a tool to completion and returns exit code", async () => {
    // ...
  });

  it("aborts a running tool and replaces the worker", async () => {
    // ...
  });

  it("times out after 5 minutes", async () => {
    // Use vi.useFakeTimers + vi.advanceTimersByTime.
  });
});
```

(Implementer: vitest Worker support is limited. If a real Worker doesn't work, mock `globalThis.Worker` to a class that takes a callback for `postMessage` and exposes `terminate()`. Either way, the test must verify behavior, not just that Worker is constructed.)

### Step 5: Run + commit

`feat(phase-3b/T3): ToolPool with abort and timeout (worker stub)`

---

## Task 4: WASI fs imports via JSPI Suspending

**Files:**
- Create: `src/agent/wasi-fs-tauri.ts` — factories that build JSPI-Suspending-wrapped WASI fs imports
- Create: `tests/wasi-fs-tauri.test.ts`
- Modify: `src/tool-worker/entry.ts` — real WASI integration

### Step 1: Research browser_wasi_shim's import shape

The implementer should:
1. Read `node_modules/@bjorn3/browser_wasi_shim/dist/*.d.ts` to understand `WASI` constructor + `getImportObject()` output.
2. Determine which fs syscalls are exposed under `wasi_snapshot_preview1.{fd_*, path_*}`.
3. Decide which need wrapping (anything that touches the Tauri-backed `/work` preopen) vs which pass through (anything `MemFS` handles for `/tmp`).

### Step 2: Implement wasi-fs-tauri.ts

The exact shape depends on Step 1's findings. The skeleton:

```typescript
// src/agent/wasi-fs-tauri.ts
// Build an import-object delta that replaces each filesystem-touching
// WASI syscall with a JSPI Suspending wrapper that calls into Tauri's
// fs_bridge for paths under the /work preopen. All other syscalls pass
// through unchanged.

import { invoke } from "@tauri-apps/api/core";

// Each WASI fs syscall has a signature defined by the spec
// (https://github.com/WebAssembly/WASI/blob/main/legacy/preview1/docs.md).
// We mirror those signatures here.

export interface TauriFsImports {
  // Wrapping each syscall: the async impl gets called via JSPI suspension
  // when the WASM invokes the (looks-sync to it) import.
  fd_read: (fd: number, iovs: number, iovsLen: number, nread: number) => Promise<number>;
  fd_write: (fd: number, iovs: number, iovsLen: number, nwritten: number) => Promise<number>;
  path_open: (...args: any[]) => Promise<number>;
  // ... ~17 more
}

export function buildTauriFsImports(memory: WebAssembly.Memory): TauriFsImports {
  // TODO: full implementation per browser_wasi_shim's fd table model.
  // Each syscall reads pointers/lengths out of `memory.buffer`, calls
  // the corresponding Tauri fs_bridge command, and writes results back.
  // ...
}

export function wrapWithSuspending(imports: TauriFsImports): Record<string, WebAssembly.Function> {
  const result: Record<string, any> = {};
  for (const [name, fn] of Object.entries(imports)) {
    result[name] = new (WebAssembly as any).Suspending(fn);
  }
  return result;
}
```

(This task is genuinely the riskiest part of Phase 3b. The implementer should:
- Spike a single syscall round-trip first (e.g., `fd_write` to stdout)
- Verify JSPI suspension works through the WASM↔JS boundary
- Then expand to the full ~20 fs syscalls)

### Step 3: Update tool-worker/entry.ts to use real WASI

```typescript
import { WASI, OpenFile, File, PreopenDirectory } from "@bjorn3/browser_wasi_shim";
import type { ToolRunRequest, ToolWorkerMessage } from "../agent/tool-pool-protocol";
import { buildTauriFsImports, wrapWithSuspending } from "../agent/wasi-fs-tauri";

self.onmessage = async (ev) => {
  const msg = ev.data as ToolRunRequest;
  if (msg.type !== "run") return;

  const stdout = new ChunkSink((chunk) => postMessage({ type: "stdout", runId: msg.runId, chunk } satisfies ToolWorkerMessage));
  const stderr = new ChunkSink((chunk) => postMessage({ type: "stderr", runId: msg.runId, chunk } satisfies ToolWorkerMessage));

  const fds = [
    new OpenFile(new File(msg.stdin)),
    stdout.toOpenFile(),
    stderr.toOpenFile(),
    ...buildPreopens(msg.preopens),
  ];

  const wasi = new WASI([...msg.args], Object.entries(msg.env).map(([k, v]) => `${k}=${v}`), fds);

  const memory = new WebAssembly.Memory({ initial: 16, maximum: 4096 });
  const baseImports = wasi.getImportObject();
  const tauriFs = wrapWithSuspending(buildTauriFsImports(memory));

  const importObject = {
    ...baseImports,
    wasi_snapshot_preview1: { ...baseImports.wasi_snapshot_preview1, ...tauriFs, memory },
  };

  try {
    const instance = await WebAssembly.instantiate(msg.module, importObject);
    const startPromising = (WebAssembly as any).promising((instance.exports as any)._start);
    await startPromising();
    postMessage({ type: "done", runId: msg.runId, exitCode: 0 } satisfies ToolWorkerMessage);
  } catch (err: any) {
    if (err?.code !== undefined && typeof err.code === "number") {
      postMessage({ type: "done", runId: msg.runId, exitCode: err.code } satisfies ToolWorkerMessage);
    } else {
      postMessage({ type: "crashed", runId: msg.runId, error: String(err?.message ?? err) } satisfies ToolWorkerMessage);
    }
  }
};

// Tiny helper class — emits postMessage chunks for each write.
class ChunkSink { /* ... */ }
function buildPreopens(map: Record<string, "memfs" | "tauri">) { /* ... */ }
```

### Step 4: Unit tests

`tests/wasi-fs-tauri.test.ts` — at minimum, exercise `fd_write` to stdout with a mocked memory + verify it calls Tauri's `fs_write_file` (or buffers correctly for stdout/stderr). Don't try to round-trip JSPI in vitest's Node env — that's an integration test for the Android emulator.

### Step 5: Commit

`feat(phase-3b/T4): real WASI + JSPI Suspending wrappers for fs imports`

---

## Task 5: Wire it all together

**Files:**
- Modify: `src/agent/worker.ts` — instantiate BashToolEnv + ToolPool at boot
- Modify: `src/agent/execution-env-adapter.ts` — `bashOps.exec` routes to ToolPool
- Modify: `src/agent/pi-rpc-server.ts` — `bash`, `abort_bash`, `get_commands` handlers
- Modify: `src/pi-rpc/types.ts` — three new commands + add `runId` to `tool_execution_start`
- Modify: `src/pi-rpc/client.ts` — `sendBash` / `sendAbortBash` / `sendGetCommands` helpers
- Modify: `src/extensions-default/permission-gate.ts` — `GATED_TOOLS.add("bash")`
- Modify: `tests/permission-gate.test.ts` — assertion
- Modify: `tests/execution-env-adapter.test.ts` — bash round-trip via mock ToolPool

### Step 1: Types

```typescript
// src/pi-rpc/types.ts additions
| { id: string; type: "bash"; command: string; cwd?: string; env?: Record<string, string>; stdin?: string }
| { id: string; type: "abort_bash"; runId: string }
| { id: string; type: "get_commands" }
```

And modify the `tool_execution_start` event:

```typescript
| { type: "tool_execution_start"; toolCallId: string; toolName: string; runId?: string }
```

(Additive — `runId` is optional so existing tools don't need to know about it.)

### Step 2: permission-gate

`src/extensions-default/permission-gate.ts`:

```typescript
const GATED_TOOLS = new Set(["write", "edit", "bash"]);
```

### Step 3: Adapter

`src/agent/execution-env-adapter.ts` `bashOps.exec`:

```typescript
readonly bashOps: BashOperations = {
  exec: async ({ command, args, env, cwd, stdin }, toolCallSignal) => {
    if (this.bashToolEnv.degraded) {
      throw new Error("bash unavailable: JSPI not supported in this WebView (Chromium 137+ required)");
    }
    const module = this.bashToolEnv.getModule("wash.wasm");
    if (!module) {
      throw new Error("bash unavailable: wash.wasm not bundled (see src-tauri/resources/wasm/README.md)");
    }
    const { runId, result } = await this.toolPool.run({
      module,
      args: ["wash", "-c", command, ...(args ?? [])],
      env: env ?? {},
      stdin: stdin ? new TextEncoder().encode(stdin) : new Uint8Array(),
      cwd: cwd ?? "/work",
      preopens: { "/tmp": "memfs", "/work": "tauri" },
    });

    toolCallSignal?.onAbort(() => this.toolPool.abort(runId));
    const final = await result;
    return {
      stdout: new TextDecoder().decode(final.stdout),
      stderr: new TextDecoder().decode(final.stderr),
      exitCode: final.exitCode ?? -1,
    };
  },
};
```

(The exact `BashOperations.exec` signature comes from `@earendil-works/pi-coding-agent`'s tool-definitions. Implementer should read that .d.ts.)

### Step 4: Worker.ts boot wiring

In `src/agent/worker.ts`, after the OPFS prime and before the factory:

```typescript
const bashToolEnv = new BashToolEnv(invoke);
await bashToolEnv.initialize([
  "wash.wasm", "coreutils.wasm", "findutils.wasm", "diffutils.wasm", "ripgrep.wasm",
]);
const toolPool = new ToolPool();
```

Pass `bashToolEnv` and `toolPool` into `ExecutionEnvAdapter`.

### Step 5: pi-rpc-server handlers

```typescript
case "bash": {
  const result = await currentSession.exec(...); // route through agent's bash tool — or call BashOperations.exec directly via toolPool
  ackResult({ runId, stdout, stderr, exitCode });
  break;
}
case "abort_bash": {
  toolPool.abort(command.runId);
  ack();
  break;
}
case "get_commands": {
  ackResult([
    { name: "/bash", description: "Run a bash command" },
    { name: "/help", description: "Show available commands" },
    { name: "/clear", description: "Clear the chat history" },
  ]);
  break;
}
```

(Phase 5 will replace the hardcoded `/help` `/clear` list with extension-contributed commands.)

### Step 6: client.ts helpers

Add `sendBash`, `sendAbortBash`, `sendGetCommands` following existing send patterns.

### Step 7: Test additions

Update `tests/permission-gate.test.ts` to include a `"bash"` case (assert it prompts). Update `tests/execution-env-adapter.test.ts` to round-trip `bashOps.exec` through a mocked ToolPool.

### Step 8: Commit

`feat(phase-3b/T5): wire BashToolEnv + ToolPool into adapter, Pi RPC, permission-gate`

---

## Task 6: Final verification

### Step 1: All three test suites

```bash
npm run build       # typecheck + vite build
npx vitest run      # unit
npm run test:e2e    # Playwright
```

### Step 2: Android emulator (the real test)

```
npm run test:android:build
npm run test:android:install
npx vitest run --config vitest.android.config.ts
```

Existing 12 specs must still pass. **If real binaries are present**, add a new android spec `tests/android/bash.spec.ts` that:
- Boots the app on the emulator
- Sends a chat message that triggers `bashOps.exec` (e.g., "list files in /tmp")
- Asserts the assistant's reply contains output

If real binaries are absent (the common case), assert via Pi RPC round-trip that `bash` command returns a "bash unavailable: wash.wasm not bundled" error and the worker doesn't crash.

### Step 3: docs

Append a brief Phase 3b completion line in `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md`.

### Step 4: Final commit

`feat(phase-3b): complete — bash tool wired through JSPI ToolPool`

---

## Self-Review Checklist

- [x] No SAB / Atomics.wait references in new code — JSPI only.
- [x] Every WASM-touching code path checks `BashToolEnv.degraded` and fails with an actionable message.
- [x] Allowlist in `asset_serving.rs` is the same as the names BashToolEnv loads at boot.
- [x] tiny-exit.wasm fixture is committed (the only WASM in git).
- [x] `tauri.conf.json` `bundle.resources` includes `resources/wasm/*` (glob picks up tiny-exit + any external binaries).
- [x] `permission-gate` adds "bash" to GATED_TOOLS.
- [x] Each task ends with a commit step.
- [x] Final task verifies all three suites including Android.
