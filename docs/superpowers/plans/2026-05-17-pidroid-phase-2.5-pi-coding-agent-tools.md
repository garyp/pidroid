# PiDroid Phase 2.5: Replace Custom Tools with pi-coding-agent — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace Phase 2's hand-rolled `tools.ts` with `@earendil-works/pi-coding-agent`'s real tool implementations (`createCodingTools`), wired through pluggable Operations interfaces that route I/O to Tauri `fs_bridge` commands.

**Architecture:** pi-coding-agent is Node.js-only as published, but its per-tool Operations interfaces (`ReadOperations`, `EditOperations`, etc.) let us intercept all I/O before any Node.js code runs. We stub Node.js built-ins at the Vite layer (`resolve.alias`) so the bundle compiles; at runtime our Operations implementations delegate every read/write/stat to Tauri `fs_bridge` commands. The Rust sandbox remains unchanged.

**Tech Stack:** `@earendil-works/pi-coding-agent@0.74.0`, `path-browserify`, `eventemitter3`, `buffer` (polyfill), Vite `resolve.alias` stubs, existing Tauri `fs_bridge` Rust commands.

---

## Why this replaces Phase 2's approach

Phase 2 wrote six tools from scratch (`src/agent/tools.ts`). That was Path 2 ("re-implement on top of Agent") from the original architecture discussion — the 2-3× more work option that was explicitly rejected. Phase 2.5 implements Path 1: use pi-coding-agent's tools with browser-environment stubs, as recorded in the Phase 1 plan's "Spec deviations" note.

---

## File structure (Phase 2.5 changes)

```
pidroid/
├── package.json                             # add pi-coding-agent, path-browserify, eventemitter3, buffer
├── vite.config.ts                           # MODIFY: add resolve.alias for Node.js stubs
├── src/
│   ├── stubs/                               # NEW: browser stubs for Node.js built-ins
│   │   ├── empty.ts                         # catch-all empty stub
│   │   ├── node-fs.ts                       # fs stub (throws if called; Operations intercept first)
│   │   ├── node-os.ts                       # minimal os stub
│   │   ├── node-crypto.ts                   # crypto stub using Web Crypto
│   │   ├── node-url.ts                      # fileURLToPath via URL API
│   │   └── proper-lockfile.ts               # no-op lock/unlock (single-process Web Worker)
│   └── agent/
│       ├── execution-env-adapter.ts         # REWRITE: expose Operations interfaces, not FileSystem
│       ├── worker.ts                        # MODIFY: createCodingTools instead of createTools
│       └── tools.ts                         # DELETE
├── tests/
│   ├── execution-env-adapter.test.ts        # REWRITE: test Operations interface methods
│   └── tools.test.ts                        # DELETE
```

**Unchanged from Phase 2:** all Rust code (`fs_bridge.rs`, `auth_storage.rs`, `lib.rs`, `Cargo.toml`), Tauri config, `pi-rpc-server.ts`, `pi-rpc/types.ts`, `pi-rpc/client.ts`, UI components, Settings view, `pi-rpc-roundtrip.test.ts`.

---

## Task 1: Install packages and create Node.js stubs

**Files:**
- Modify: `package.json` (via npm install)
- Create: `src/stubs/empty.ts`
- Create: `src/stubs/node-fs.ts`
- Create: `src/stubs/node-os.ts`
- Create: `src/stubs/node-crypto.ts`
- Create: `src/stubs/node-url.ts`
- Create: `src/stubs/proper-lockfile.ts`
- Modify: `vite.config.ts`

- [ ] **Step 1: Install packages**

```bash
cd /home/gary/mydata/code/personal/pidroid
npm install @earendil-works/pi-coding-agent@0.74.0 path-browserify eventemitter3 buffer
npm install -D @types/path-browserify
```

Expected: no errors; `package.json` updated.

- [ ] **Step 2: Create `src/stubs/empty.ts`**

```ts
export default {};
```

- [ ] **Step 3: Create `src/stubs/node-fs.ts`**

pi-coding-agent uses these fs symbols in its default implementations, which are bypassed by our Operations interfaces. This stub satisfies the bundler. If any path is accidentally reached at runtime, it throws with a clear message.

```ts
const notAvailable = (name: string) => (): never => {
  throw new Error(`node:fs.${name} is not available — I/O must go through Operations interfaces`);
};

export const readFileSync = notAvailable("readFileSync");
export const writeFileSync = notAvailable("writeFileSync");
export const mkdirSync = notAvailable("mkdirSync");
export const existsSync = notAvailable("existsSync");
export const readdirSync = notAvailable("readdirSync");
export const statSync = notAvailable("statSync");
export const lstatSync = notAvailable("lstatSync");
export const rmSync = notAvailable("rmSync");
export const copyFileSync = notAvailable("copyFileSync");
export const accessSync = notAvailable("accessSync");
export const createWriteStream = notAvailable("createWriteStream");
export const createReadStream = notAvailable("createReadStream");
export const readFile = notAvailable("readFile");
export const writeFile = notAvailable("writeFile");
export const mkdir = notAvailable("mkdir");
export const stat = notAvailable("stat");
export const lstat = notAvailable("lstat");
export const access = notAvailable("access");
export const readdir = notAvailable("readdir");
export const rm = notAvailable("rm");
export const realpathSync = Object.assign(notAvailable("realpathSync"), {
  native: notAvailable("realpathSync.native"),
});
export const promises = {
  readFile: notAvailable("promises.readFile"),
  writeFile: notAvailable("promises.writeFile"),
  mkdir: notAvailable("promises.mkdir"),
  stat: notAvailable("promises.stat"),
  access: notAvailable("promises.access"),
  readdir: notAvailable("promises.readdir"),
  rm: notAvailable("promises.rm"),
};
export default {
  readFileSync, writeFileSync, mkdirSync, existsSync, readdirSync, statSync,
  lstatSync, rmSync, copyFileSync, accessSync, createWriteStream, createReadStream,
  readFile, writeFile, mkdir, stat, lstat, access, readdir, rm, realpathSync, promises,
};
```

- [ ] **Step 4: Create `src/stubs/node-os.ts`**

```ts
export const homedir = () => "/home/user";
export const tmpdir = () => "/tmp";
export const platform = () => "linux";
export const EOL = "\n";
export const arch = () => "arm64";
export default { homedir, tmpdir, platform, EOL, arch };
```

- [ ] **Step 5: Create `src/stubs/node-crypto.ts`**

`createHash` is not available synchronously in the browser. `randomBytes` and `randomUUID` work via Web Crypto. If pi-coding-agent's tool code calls `createHash` at runtime (unlikely — it's used in auth/resource loading, not tools), it will throw clearly.

```ts
export function createHash(_algorithm: string): never {
  throw new Error("node:crypto.createHash is not available in the browser");
}

export function randomBytes(size: number): Uint8Array {
  const bytes = new Uint8Array(size);
  globalThis.crypto.getRandomValues(bytes);
  return bytes;
}

export function randomUUID(): string {
  return globalThis.crypto.randomUUID();
}

export const webcrypto = globalThis.crypto;

export default { createHash, randomBytes, randomUUID, webcrypto };
```

- [ ] **Step 6: Create `src/stubs/node-url.ts`**

```ts
export function fileURLToPath(url: string | URL): string {
  const u = typeof url === "string" ? new URL(url) : url;
  return u.pathname;
}

export function pathToFileURL(path: string): URL {
  return new URL("file://" + path);
}

export default { fileURLToPath, pathToFileURL };
```

- [ ] **Step 7: Create `src/stubs/proper-lockfile.ts`**

pi-coding-agent uses `proper-lockfile` for auth credential storage and settings. We're in a single-process Web Worker, so in-memory serialisation (which pi-coding-agent already does for file mutations via `withFileMutationQueue`) is sufficient. No actual locking needed.

```ts
export async function lock(
  _path: string,
  _opts?: unknown,
): Promise<() => Promise<void>> {
  return () => Promise.resolve();
}

export async function unlock(_path: string): Promise<void> {}

export function lockSync(_path: string, _opts?: unknown): () => void {
  return () => {};
}

export function unlockSync(_path: string): void {}

export async function check(_path: string, _opts?: unknown): Promise<boolean> {
  return false;
}

export function checkSync(_path: string, _opts?: unknown): boolean {
  return false;
}

export default { lock, unlock, lockSync, unlockSync, check, checkSync };
```

- [ ] **Step 8: Update `vite.config.ts` with Node.js stub aliases**

Read the current `vite.config.ts` first. Then replace it with:

```ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
      // Node.js built-in stubs — pi-coding-agent imports these but our
      // Operations interfaces intercept all I/O before Node.js code runs.
      "node:fs": "/src/stubs/node-fs.ts",
      "fs": "/src/stubs/node-fs.ts",
      "node:path": "path-browserify",
      "path": "path-browserify",
      "node:os": "/src/stubs/node-os.ts",
      "os": "/src/stubs/node-os.ts",
      "node:crypto": "/src/stubs/node-crypto.ts",
      "crypto": "/src/stubs/node-crypto.ts",
      "node:readline": "/src/stubs/empty.ts",
      "readline": "/src/stubs/empty.ts",
      "node:child_process": "/src/stubs/empty.ts",
      "child_process": "/src/stubs/empty.ts",
      "node:module": "/src/stubs/empty.ts",
      "node:url": "/src/stubs/node-url.ts",
      "url": "/src/stubs/node-url.ts",
      "node:events": "eventemitter3",
      "events": "eventemitter3",
      "node:buffer": "buffer",
      "buffer": "buffer",
      // Third-party Node-only packages used by pi-coding-agent
      "undici": "/src/stubs/empty.ts",
      "proper-lockfile": "/src/stubs/proper-lockfile.ts",
      "@silvia-odwyer/photon-node": "/src/stubs/empty.ts",
      "jiti": "/src/stubs/empty.ts",
      "@earendil-works/pi-tui": "/src/stubs/empty.ts",
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  worker: {
    format: "es",
  },
  build: {
    target: "es2022",
    sourcemap: true,
  },
});
```

- [ ] **Step 9: Verify the build compiles**

```bash
npm run build 2>&1 | tail -30
```

Expected: build succeeds. If it fails with "Cannot find module X", add X to the alias map. Common additional stubs needed: `node:assert`, `node:stream`, `node:util`, `node:string_decoder` — add them pointing to `/src/stubs/empty.ts`.

If the build succeeds but shows warnings about unresolved imports, note them for follow-up but proceed.

- [ ] **Step 10: Run existing tests to confirm they still pass**

```bash
npm test 2>&1 | tail -20
```

Expected: all 24 existing tests still pass. (The stub aliases affect only the Vite bundle, not Vitest's Node.js environment, so existing tests are unaffected.)

- [ ] **Step 11: Commit**

```bash
git add package.json package-lock.json vite.config.ts src/stubs/
git commit -m "feat: add Node.js browser stubs and pi-coding-agent dependency"
```

---

## Task 2: Implement Operations adapters

**Files:**
- Rewrite: `src/agent/execution-env-adapter.ts`
- Rewrite: `tests/execution-env-adapter.test.ts`

pi-coding-agent's tool factories accept per-tool Operations interfaces instead of a unified FileSystem. We rewrite `ExecutionEnvAdapter` to expose these interfaces, each backed by Tauri `fs_bridge` invocations.

**Path convention:** pi-coding-agent calls Operations with absolute paths resolved against `cwd`. We use virtual cwd `"/"`. Our Operations implementations strip the leading `/` before calling Tauri (Tauri's `fs_bridge` treats paths relative to the app data sandbox root, stripping any leading `/` via `raw.trim_start_matches('/')`).

- [ ] **Step 1: Inspect pi-coding-agent's Operations types**

After installing, confirm the exact export names and signatures:

```bash
grep -n "ReadOperations\|EditOperations\|WriteOperations\|GrepOperations\|FindOperations\|LsOperations\|BashOperations\|createCodingTools\|createReadTool" \
  /home/gary/mydata/code/personal/pidroid/node_modules/@earendil-works/pi-coding-agent/dist/index.d.ts | head -40
```

Note the exact type names and import paths for use in the implementation below. If the names differ from what's shown here, adjust accordingly.

- [ ] **Step 2: Write failing tests**

Replace `tests/execution-env-adapter.test.ts`:

```ts
import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

describe("ExecutionEnvAdapter Operations", () => {
  let adapter: ExecutionEnvAdapter;

  beforeEach(() => {
    mockInvoke.mockReset();
    adapter = new ExecutionEnvAdapter();
  });

  describe("readOps.readFile", () => {
    it("calls fs_read_file with path stripped of leading slash", async () => {
      mockInvoke.mockResolvedValue("hello world");
      const buf = await adapter.readOps.readFile("/src/foo.ts");
      expect(mockInvoke).toHaveBeenCalledWith("fs_read_file", { path: "src/foo.ts" });
      expect(buf.toString()).toBe("hello world");
    });
  });

  describe("readOps.access", () => {
    it("resolves when file exists", async () => {
      mockInvoke.mockResolvedValue(true);
      await expect(adapter.readOps.access("/src/foo.ts")).resolves.toBeUndefined();
    });

    it("rejects when file does not exist", async () => {
      mockInvoke.mockResolvedValue(false);
      await expect(adapter.readOps.access("/src/missing.ts")).rejects.toThrow("ENOENT");
    });
  });

  describe("writeOps.writeFile", () => {
    it("calls fs_write_file", async () => {
      mockInvoke.mockResolvedValue(undefined);
      await adapter.writeOps.writeFile("/out/bar.ts", "content");
      expect(mockInvoke).toHaveBeenCalledWith("fs_write_file", {
        path: "out/bar.ts",
        content: "content",
      });
    });
  });

  describe("writeOps.mkdir", () => {
    it("calls fs_mkdir", async () => {
      mockInvoke.mockResolvedValue(undefined);
      await adapter.writeOps.mkdir("/out/dir");
      expect(mockInvoke).toHaveBeenCalledWith("fs_mkdir", { path: "out/dir" });
    });
  });

  describe("grepOps.isDirectory", () => {
    it("returns true for directories", async () => {
      mockInvoke.mockResolvedValue({ is_file: false, is_dir: true, size: 0, modified_ms: null });
      expect(await adapter.grepOps.isDirectory("/some/dir")).toBe(true);
    });

    it("returns false for files", async () => {
      mockInvoke.mockResolvedValue({ is_file: true, is_dir: false, size: 42, modified_ms: null });
      expect(await adapter.grepOps.isDirectory("/some/file.ts")).toBe(false);
    });
  });

  describe("grepOps.readFile", () => {
    it("returns file content as string", async () => {
      mockInvoke.mockResolvedValue("line1\nline2");
      const result = await adapter.grepOps.readFile("/src/foo.ts");
      expect(result).toBe("line1\nline2");
    });
  });

  describe("lsOps.readdir", () => {
    it("returns entry names", async () => {
      mockInvoke.mockResolvedValue([
        { name: "a.ts", is_file: true, is_dir: false, size: 10 },
        { name: "b", is_file: false, is_dir: true, size: 0 },
      ]);
      const names = await adapter.lsOps.readdir("/src");
      expect(names).toEqual(["a.ts", "b"]);
    });
  });

  describe("lsOps.stat", () => {
    it("returns stat with isDirectory method", async () => {
      mockInvoke.mockResolvedValue({ is_file: false, is_dir: true, size: 0, modified_ms: null });
      const s = await adapter.lsOps.stat("/some/dir");
      expect(s.isDirectory()).toBe(true);
    });
  });

  describe("findOps.exists", () => {
    it("delegates to fs_exists", async () => {
      mockInvoke.mockResolvedValue(true);
      expect(await adapter.findOps.exists("/some/path")).toBe(true);
      expect(mockInvoke).toHaveBeenCalledWith("fs_exists", { path: "some/path" });
    });
  });
});
```

- [ ] **Step 3: Run tests to confirm failure**

```bash
npm test -- tests/execution-env-adapter.test.ts 2>&1 | tail -10
```

Expected: FAIL — `ExecutionEnvAdapter` no longer has `readOps` etc.

- [ ] **Step 4: Rewrite `src/agent/execution-env-adapter.ts`**

First check the exact types exported by pi-coding-agent (Step 1 above). Then write:

```ts
import { invoke } from "@tauri-apps/api/core";
import { Buffer } from "buffer";
import type {
  ReadOperations,
  EditOperations,
  WriteOperations,
  GrepOperations,
  FindOperations,
  LsOperations,
  BashOperations,
} from "@earendil-works/pi-coding-agent";
import { minimatch } from "minimatch";

// Virtual working directory root. pi-coding-agent resolves relative paths
// to absolute paths before calling our Operations; we strip the leading "/"
// before passing to Tauri (fs_bridge prepends the real sandbox root).
export const VIRTUAL_CWD = "/";

function tauriPath(absolutePath: string): string {
  return absolutePath.replace(/^\/+/, "");
}

export class ExecutionEnvAdapter {
  readonly readOps: ReadOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly editOps: EditOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly writeOps: WriteOperations = {
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    mkdir: async (absolutePath) => {
      await invoke("fs_mkdir", { path: tauriPath(absolutePath) });
    },
  };

  readonly grepOps: GrepOperations = {
    isDirectory: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return raw.is_dir;
    },
    readFile: async (absolutePath) => {
      return invoke("fs_read_file", { path: tauriPath(absolutePath) });
    },
  };

  readonly lsOps: LsOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    stat: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return { isDirectory: () => raw.is_dir };
    },
    readdir: async (absolutePath) => {
      const entries: Array<{ name: string }> = await invoke("fs_readdir", {
        path: tauriPath(absolutePath),
      });
      return entries.map((e) => e.name);
    },
  };

  readonly findOps: FindOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    glob: async (pattern, cwd, { ignore, limit }) => {
      const results: string[] = [];

      const walk = async (dirPath: string): Promise<void> => {
        if (results.length >= limit) return;
        let entries: Array<{ name: string; is_dir: boolean }>;
        try {
          entries = await invoke("fs_readdir", { path: tauriPath(dirPath) });
        } catch {
          return;
        }
        for (const entry of entries) {
          if (results.length >= limit) break;
          const childAbs = dirPath === "/" ? `/${entry.name}` : `${dirPath}/${entry.name}`;
          const rel = childAbs.slice(cwd.length).replace(/^\//, "");
          if (ignore.some((ig) => minimatch(rel, ig, { dot: true }))) continue;
          if (!entry.is_dir && minimatch(rel, pattern, { dot: true })) {
            results.push(childAbs);
          }
          if (entry.is_dir) await walk(childAbs);
        }
      };

      await walk(cwd);
      return results;
    },
  };

  // bash is Phase 3 (ToolPool + WASM wash). Providing a stub so pi-coding-agent
  // can still include the bash tool definition; it returns a clear error if invoked.
  readonly bashOps: BashOperations = {
    exec: async (_command, _cwd, { onData }) => {
      const msg = Buffer.from("bash tool not available in Phase 2 (requires WASM ToolPool)");
      onData(msg);
      return { exitCode: 1 };
    },
  };
}
```

**Note:** If `BashOperations` is not exported from pi-coding-agent (check Step 1), omit `bashOps` and exclude the bash tool when calling `createCodingTools` (see Task 3).

**Note:** If `minimatch` is not directly importable (it may be an internal dep), install it: `npm install minimatch`.

- [ ] **Step 5: Run tests to confirm they pass**

```bash
npm test -- tests/execution-env-adapter.test.ts 2>&1 | tail -15
```

Expected: all tests PASS.

- [ ] **Step 6: Run full test suite**

```bash
npm test 2>&1 | tail -15
```

Expected: all tests pass.

- [ ] **Step 7: Commit**

```bash
git add src/agent/execution-env-adapter.ts tests/execution-env-adapter.test.ts
git commit -m "refactor: replace FileSystem interface with pi-coding-agent Operations adapters"
```

---

## Task 3: Wire pi-coding-agent tools; remove hand-rolled tools.ts

**Files:**
- Modify: `src/agent/worker.ts`
- Delete: `src/agent/tools.ts`
- Delete: `tests/tools.test.ts`

- [ ] **Step 1: Inspect createCodingTools signature**

```bash
grep -n "createCodingTools\|createReadTool\|ToolsOptions\|BashOperations" \
  /home/gary/mydata/code/personal/pidroid/node_modules/@earendil-works/pi-coding-agent/dist/index.d.ts | head -20
```

Determine:
- Does `createCodingTools` accept an options object with per-tool operations? Or do individual factory calls accept operations?
- Can bash be excluded? (Look for `exclude`, `tools`, or similar option.)

The implementation below assumes `createCodingTools(cwd, { readOperations, editOperations, writeOperations, grepOperations, findOperations, lsOperations, bashOperations })` or similar. Adjust to match the actual API.

- [ ] **Step 2: Update `src/agent/worker.ts`**

Read the current `worker.ts`. Replace the `createTools(adapter.fileSystem)` call with pi-coding-agent's `createCodingTools`. The fetch polyfill, real LLM wiring, and `getApiKey` are unchanged.

```ts
// IMPORTANT: polyfill fetch BEFORE any imports that call fetch.
import { fetch as tauriHttpFetch } from "@tauri-apps/plugin-http";
(globalThis as any).fetch = tauriHttpFetch;

import { invoke } from "@tauri-apps/api/core";
import { getModel, streamSimple } from "@earendil-works/pi-ai";
import type { StreamFn } from "@earendil-works/pi-agent-core";
import { createCodingTools } from "@earendil-works/pi-coding-agent";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";

const workerSelf = self as unknown as RpcPort;

const adapter = new ExecutionEnvAdapter();

// createCodingTools returns pi-coding-agent's canonical read/write/edit/grep/find/ls tools
// wired to our Tauri-backed Operations. Bash is included but returns a Phase-3-pending
// error if invoked — it becomes functional in Phase 3 when ToolPool + WASM wash lands.
//
// ADJUST: if the actual API signature differs, adapt here. Check:
//   createCodingTools(cwd, options) vs createReadTool(cwd, opts) + createWriteTool(cwd, opts) etc.
const tools = createCodingTools(VIRTUAL_CWD, {
  readOperations: adapter.readOps,
  editOperations: adapter.editOps,
  writeOperations: adapter.writeOps,
  grepOperations: adapter.grepOps,
  findOperations: adapter.findOps,
  lsOperations: adapter.lsOps,
  bashOperations: adapter.bashOps,
});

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
    apiKey: undefined,
  });

createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools,
});

console.log("[pidroid] agent worker started (real LLM + pi-coding-agent tools)");
```

**If `createCodingTools` has a different options shape**, adapt to the actual API. For example if it only takes `cwd` with no overrides and tools are created individually:

```ts
import { createReadTool, createWriteTool, createEditTool, createGrepTool, createFindTool, createLsTool } from "@earendil-works/pi-coding-agent";

const tools = [
  createReadTool(VIRTUAL_CWD, { operations: adapter.readOps }),
  createWriteTool(VIRTUAL_CWD, { operations: adapter.writeOps }),
  createEditTool(VIRTUAL_CWD, { operations: adapter.editOps }),
  createGrepTool(VIRTUAL_CWD, { operations: adapter.grepOps }),
  createFindTool(VIRTUAL_CWD, { operations: adapter.findOps }),
  createLsTool(VIRTUAL_CWD, { operations: adapter.lsOps }),
  // bash deferred to Phase 3
];
```

Use whichever pattern the actual API supports.

- [ ] **Step 3: Delete `src/agent/tools.ts` and `tests/tools.test.ts`**

```bash
rm /home/gary/mydata/code/personal/pidroid/src/agent/tools.ts
rm /home/gary/mydata/code/personal/pidroid/tests/tools.test.ts
```

- [ ] **Step 4: Build to verify TypeScript compiles**

```bash
npm run build 2>&1 | tail -20
```

Expected: no errors. If there are TypeScript errors about Operations interface mismatches, fix the adapter types to match pi-coding-agent's exact exported types (confirmed in Step 1).

If the build fails with new unresolved Node.js module errors introduced by pi-coding-agent, add them to the `resolve.alias` map in `vite.config.ts` pointing to `/src/stubs/empty.ts`.

- [ ] **Step 5: Run full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: all remaining tests pass. The tools.test.ts and its 12 tests are gone; the other 12 tests (execution-env-adapter, mock-llm, pi-rpc-roundtrip) should all pass.

The tool execution round-trip test in `pi-rpc-roundtrip.test.ts` uses a faux provider with a `greet` tool — it does not test pi-coding-agent's tools directly, so it should still pass unchanged.

- [ ] **Step 6: Commit**

```bash
git add src/agent/worker.ts
git rm src/agent/tools.ts tests/tools.test.ts
git commit -m "feat: wire pi-coding-agent createCodingTools via Operations adapters; remove hand-rolled tools.ts"
```

---

## Task 4: Done-criteria check

- [ ] **Step 1: Run full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: all tests pass. Count should be ≥ 12 (execution-env-adapter: ~12, mock-llm: 1, pi-rpc-roundtrip: 3).

- [ ] **Step 2: Verify frontend build**

```bash
npm run build 2>&1 | tail -10
```

Expected: clean build, no errors. Worker bundle should include pi-coding-agent tools.

- [ ] **Step 3: Verify Rust still compiles**

```bash
cd src-tauri && cargo check 2>&1 | tail -5
```

Expected: `Finished` with no errors. (Rust is unchanged; this is a sanity check.)

- [ ] **Step 4: Update README Phase status**

In `README.md`, update:
```
- ✅ Phase 2: Real LLM providers, pi-coding-agent tools via Operations adapters, Tauri Rust bridges
```

- [ ] **Step 5: Tag**

```bash
git add README.md
git commit -m "docs: update Phase 2 status to reflect pi-coding-agent tools" 2>/dev/null || true
git tag v0.2.1-phase2.5
git log --oneline -5
```

---

## Self-review

**Spec coverage check:**

| Requirement | Implemented by | Status |
|---|---|---|
| Tools from pi-coding-agent, not hand-rolled | `createCodingTools` + Operations adapters | ✅ |
| Operations interfaces route I/O to Tauri fs_bridge | `ExecutionEnvAdapter` | ✅ |
| Node.js stubs satisfy bundler without runtime execution | `src/stubs/` + `vite.config.ts` aliases | ✅ |
| Sandbox enforcement unchanged | Rust `fs_bridge.rs` (unchanged) | ✅ |
| bash deferred to Phase 3 | `bashOps` stub returns exit code 1 | ✅ |
| All existing Phase 2 features intact | LLM wiring, auth, Settings UI unchanged | ✅ |
| Test coverage for new Operations adapter | `tests/execution-env-adapter.test.ts` | ✅ |
| Harness migration path preserved | Operations interfaces match harness's design intent | ✅ |

**Placeholder scan:** All steps include complete code. The one intentional uncertainty is the exact `createCodingTools` options shape — Step 1 of Task 3 requires reading the installed package types before writing the call.

**Type consistency:** `ExecutionEnvAdapter` exposes `readOps`, `editOps`, `writeOps`, `grepOps`, `lsOps`, `findOps`, `bashOps` — all referenced consistently between the adapter and `worker.ts`. `VIRTUAL_CWD` is a named constant exported from the adapter, not a magic string.

**Out of scope (Phase 3+):**
- `bash` tool functional implementation (ToolPool + WASM `wash`)
- Stronghold for auth_storage
- Sessions, extensions, resource loader, slash commands
- Approval gate enforcement in Rust
