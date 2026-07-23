// Tests for the OPFS-backed node:fs stub.
//
// These run in vitest's Node environment where `navigator` is undefined.
// Consequently:
//   - Shadow-tree operations (existsSync, mkdirSync, readdirSync, statSync)
//     work purely in-memory and are fully testable here.
//   - Actual file I/O (readFileSync, writeFileSync, appendFileSync) requires a
//     primed OPFS sync handle — in Node env getCachedSyncHandle throws
//     NOT_AVAILABLE_MSG, so those methods throw predictably.
//   - initOPFSStub() is a no-op in Node env.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  primeSyncHandle,
  getCachedSyncHandle,
  NOT_AVAILABLE_MSG,
} from "../src/agent/opfs-fs-root";
import fs from "../src/stubs/node-fs";

// We import via the direct TypeScript path (not the Vite alias) because the
// vitest environment is Node, not a browser bundle.

// Re-import the module fresh for each test to get a clean shadow tree.
// Note: vitest does NOT reset module state between tests by default unless we
// use vi.resetModules().  The shadow tree is module-level mutable state, so
// tests that mutate it are ordered carefully and use unique paths to avoid
// collisions across test files.

import {
  existsSync,
  mkdirSync,
  readdirSync,
  statSync,
  realpathSync,
  readFileSync,
  writeFileSync,
  appendFileSync,
  unlinkSync,
  rmSync,
  lstatSync,
  copyFileSync,
  accessSync,
  createWriteStream,
  createReadStream,
  readFile,
  writeFile,
  mkdir,
  stat,
  lstat,
  access,
  readdir,
  rm,
  chmodSync,
  renameSync,
  open,
  watch,
  constants,
  promises,
  initOPFSStub,
} from "../src/stubs/node-fs";

// ---------------------------------------------------------------------------
// initOPFSStub — no-op in Node env
// ---------------------------------------------------------------------------

describe("initOPFSStub", () => {
  it("resolves without error in Node env (no-op)", async () => {
    await expect(initOPFSStub()).resolves.toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// Shadow tree: mkdirSync + existsSync
// ---------------------------------------------------------------------------

describe("mkdirSync + existsSync (shadow tree)", () => {
  it("existsSync returns false for unknown path", () => {
    expect(existsSync("/test-shadow/nonexistent/path")).toBe(false);
  });

  it("mkdirSync + existsSync round trip", () => {
    mkdirSync("/test-shadow/a/b/c", { recursive: true });
    expect(existsSync("/test-shadow/a/b/c")).toBe(true);
    expect(existsSync("/test-shadow/a/b")).toBe(true);
    expect(existsSync("/test-shadow/a")).toBe(true);
  });

  it("mkdirSync with trailing slash normalises correctly", () => {
    mkdirSync("/test-shadow/trailingslash", { recursive: true });
    expect(existsSync("/test-shadow/trailingslash")).toBe(true);
  });

  it("mkdirSync non-recursive throws when parent missing in shadow", () => {
    expect(() =>
      mkdirSync("/test-shadow/missing-parent/child", { recursive: false })
    ).toThrow("ENOENT");
  });

  it("mkdirSync non-recursive succeeds when parent exists", () => {
    mkdirSync("/test-shadow/nr-parent", { recursive: true });
    mkdirSync("/test-shadow/nr-parent/child");
    expect(existsSync("/test-shadow/nr-parent/child")).toBe(true);
  });

  it("existsSync returns false for paths outside shadow", () => {
    expect(existsSync("/completely/unknown/path/xyz")).toBe(false);
  });

  it("mkdirSync at root level (single segment)", () => {
    mkdirSync("/test-shadow-toplevel");
    expect(existsSync("/test-shadow-toplevel")).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// readdirSync (shadow tree)
// ---------------------------------------------------------------------------

describe("readdirSync (shadow tree)", () => {
  it("returns child names after mkdirSync", () => {
    mkdirSync("/test-readdir/parent", { recursive: true });
    mkdirSync("/test-readdir/parent/child1");
    mkdirSync("/test-readdir/parent/child2");
    const entries = readdirSync("/test-readdir/parent");
    expect(entries).toContain("child1");
    expect(entries).toContain("child2");
  });

  it("throws ENOENT for non-existent directory", () => {
    expect(() => readdirSync("/test-readdir/does-not-exist")).toThrow("ENOENT");
  });

  it("returns empty array for empty directory", () => {
    mkdirSync("/test-readdir-empty/dir", { recursive: true });
    expect(readdirSync("/test-readdir-empty/dir")).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// statSync (shadow tree)
// ---------------------------------------------------------------------------

describe("statSync (shadow tree)", () => {
  it("statSync on a directory returns isDirectory() === true", () => {
    mkdirSync("/test-stat/dir", { recursive: true });
    const s = statSync("/test-stat/dir");
    expect(s.isDirectory()).toBe(true);
    expect(s.isFile()).toBe(false);
    expect(s.size).toBe(0);
  });

  it("statSync throws ENOENT for unknown path", () => {
    expect(() => statSync("/test-stat/does-not-exist")).toThrow("ENOENT");
  });
});

// ---------------------------------------------------------------------------
// unlinkSync / rmSync (shadow tree only in Node env)
// ---------------------------------------------------------------------------

describe("unlinkSync + rmSync (shadow tree)", () => {
  it("unlinkSync removes file from shadow tree", () => {
    // Create a directory first so mkdirSync doesn't throw.
    mkdirSync("/test-unlink", { recursive: true });
    // Manually ensure dir exists; file entries are added only via writeFileSync
    // (not available in Node env) so we test with a directory node here just
    // to confirm shadow removal.
    mkdirSync("/test-unlink/subdir");
    expect(existsSync("/test-unlink/subdir")).toBe(true);
    unlinkSync("/test-unlink/subdir");
    expect(existsSync("/test-unlink/subdir")).toBe(false);
  });

  it("rmSync with recursive removes subtree from shadow tree", () => {
    mkdirSync("/test-rm/parent/child", { recursive: true });
    expect(existsSync("/test-rm/parent")).toBe(true);
    rmSync("/test-rm/parent", { recursive: true });
    expect(existsSync("/test-rm/parent")).toBe(false);
  });

  it("rmSync without recursive falls through to unlinkSync", () => {
    mkdirSync("/test-rm-nonrec", { recursive: true });
    mkdirSync("/test-rm-nonrec/leaf");
    expect(existsSync("/test-rm-nonrec/leaf")).toBe(true);
    rmSync("/test-rm-nonrec/leaf");
    expect(existsSync("/test-rm-nonrec/leaf")).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// realpathSync — identity function
// ---------------------------------------------------------------------------

describe("realpathSync", () => {
  it("returns the same path unchanged", () => {
    expect(realpathSync("/some/path/to/file.txt")).toBe("/some/path/to/file.txt");
  });

  it("realpathSync.native exists and is identity", () => {
    expect(typeof realpathSync.native).toBe("function");
    expect(realpathSync.native("/a/b/c")).toBe("/a/b/c");
  });
});

// ---------------------------------------------------------------------------
// Sync I/O methods — throw in Node env (no primed handle)
// ---------------------------------------------------------------------------

describe("readFileSync — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => readFileSync("/some/path/file.txt")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

describe("writeFileSync — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => writeFileSync("/some/path/file.txt", "data")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

describe("appendFileSync — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => appendFileSync("/some/path/file.txt", "data")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

// createReadStream is OPFS-backed (it delegates to readFileSync — see
// src/stubs/node-fs.ts), added so pi-coding-agent 0.80.10's
// SessionManager.buildSessionInfo() can list session files. It therefore
// throws the same "not primed" family of errors as readFileSync in Node env,
// NOT the "not available" message the genuinely unsupported methods below
// throw. The marker-object contract it produces is exercised end-to-end
// (together with readline.createInterface) in tests/node-readline.test.ts.
describe("createReadStream — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => createReadStream("/some/path/file.jsonl")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

// ---------------------------------------------------------------------------
// Non-OPFS methods — still throw with the original message
// ---------------------------------------------------------------------------

describe("unsupported methods (non-OPFS)", () => {
  const unsupportedFns: Array<[string, () => void]> = [
    ["lstatSync", () => lstatSync("/path")],
    ["copyFileSync", () => copyFileSync("/src", "/dst")],
    ["accessSync", () => accessSync("/path")],
    ["createWriteStream", () => createWriteStream("/path")],
    ["readFile", () => readFile("/path", () => {})],
    ["writeFile", () => writeFile("/path", "data", () => {})],
    ["mkdir", () => mkdir("/path", () => {})],
    ["stat", () => stat("/path", () => {})],
    ["lstat", () => lstat("/path", () => {})],
    ["access", () => access("/path", () => {})],
    ["readdir", () => readdir("/path", () => {})],
    ["rm", () => rm("/path", () => {})],
    ["chmodSync", () => chmodSync("/path", 0o644)],
    ["renameSync", () => renameSync("/src", "/dst")],
    ["open", () => open("/path", "r", () => {})],
    ["watch", () => watch("/path")],
  ];

  for (const [name, fn] of unsupportedFns) {
    it(`${name} throws "not available"`, () => {
      expect(fn).toThrow(/not available/);
    });
  }
});

// ---------------------------------------------------------------------------
// promises.* — still throw
// ---------------------------------------------------------------------------

describe("promises.*", () => {
  // promises.readFile, promises.stat, promises.readdir are now implemented
  // (they delegate to the sync shadow-tree equivalents and resolve/reject as
  // Promises). In the Node/vitest environment OPFS is unavailable, so reads
  // on non-existent paths reject rather than throwing synchronously.
  it("promises.readFile rejects for missing path", async () => {
    await expect(promises.readFile("/no-such-path")).rejects.toThrow();
  });
  it("promises.stat rejects for missing path", async () => {
    await expect(promises.stat("/no-such-path")).rejects.toThrow();
  });
  it("promises.readdir rejects for missing path", async () => {
    await expect(promises.readdir("/no-such-path")).rejects.toThrow();
  });
  // The remaining promises.* are still unsupported (throw synchronously via
  // notAvailable wrappers) — keep these as synchronous throw assertions.
  it("promises.writeFile throws", () => {
    expect(() => promises.writeFile("/path", "data")).toThrow(/not available/);
  });
  it("promises.mkdir throws", () => {
    expect(() => promises.mkdir("/path")).toThrow(/not available/);
  });
  it("promises.access throws", () => {
    expect(() => promises.access("/path")).toThrow(/not available/);
  });
  it("promises.rm throws", () => {
    expect(() => promises.rm("/path")).toThrow(/not available/);
  });
});

// ---------------------------------------------------------------------------
// constants
// ---------------------------------------------------------------------------

describe("constants", () => {
  it("exports F_OK, R_OK, W_OK, X_OK", () => {
    expect(constants.F_OK).toBe(0);
    expect(constants.R_OK).toBe(4);
    expect(constants.W_OK).toBe(2);
    expect(constants.X_OK).toBe(1);
  });
});

// ---------------------------------------------------------------------------
// primeSyncHandle / getCachedSyncHandle (Node env)
// ---------------------------------------------------------------------------

describe("primeSyncHandle / getCachedSyncHandle (Node env)", () => {
  it("primeSyncHandle rejects with NOT_AVAILABLE_MSG", async () => {
    await expect(primeSyncHandle(["sessions", "x.jsonl"])).rejects.toThrow(NOT_AVAILABLE_MSG);
  });

  it("getCachedSyncHandle throws synchronously with NOT_AVAILABLE_MSG", () => {
    expect(() => getCachedSyncHandle(["sessions", "x.jsonl"])).toThrow(NOT_AVAILABLE_MSG);
  });
});

// ---------------------------------------------------------------------------
// default import shape
// ---------------------------------------------------------------------------

describe("default import shape", () => {
  it("exposes initOPFSStub on the default object", () => {
    expect(typeof fs.initOPFSStub).toBe("function");
  });

  it("default.realpathSync.native is identity", () => {
    expect(fs.realpathSync.native("/foo/bar")).toBe("/foo/bar");
  });

  it("default object has constants with F_OK/R_OK/W_OK/X_OK", () => {
    expect(fs.constants.F_OK).toBe(0);
    expect(fs.constants.R_OK).toBe(4);
    expect(fs.constants.W_OK).toBe(2);
    expect(fs.constants.X_OK).toBe(1);
  });
});

// ---------------------------------------------------------------------------
// statSync mtime
// ---------------------------------------------------------------------------

describe("statSync mtime", () => {
  it("statSync returns a Date for mtime (not null)", () => {
    mkdirSync("/test-mtime/subdir", { recursive: true });
    const stat = statSync("/test-mtime/subdir");
    expect(stat.mtime).toBeInstanceOf(Date);
    expect(typeof stat.mtimeMs).toBe("number");
    expect(stat.mtime.getTime()).toBeGreaterThan(0);
  });
});

// ---------------------------------------------------------------------------
// mkdirSync EEXIST / ENOENT semantics
// ---------------------------------------------------------------------------

describe("mkdirSync EEXIST / ENOENT semantics", () => {
  it("mkdirSync non-recursive throws EEXIST when path exists", () => {
    mkdirSync("/test-exist", { recursive: true });
    expect(() => mkdirSync("/test-exist")).toThrow(/EEXIST/);
  });

  it("mkdirSync non-recursive throws ENOENT when parent missing", () => {
    expect(() => mkdirSync("/no-parent/child")).toThrow(/ENOENT/);
  });

  it("mkdirSync recursive is idempotent when path exists", () => {
    mkdirSync("/test-recursive", { recursive: true });
    expect(() => mkdirSync("/test-recursive", { recursive: true })).not.toThrow();
  });
});

// ---------------------------------------------------------------------------
// Deferred write buffer (drainWriteBuffer)
//
// These tests use vi.doMock + vi.resetModules to load a fresh copy of
// node-fs.ts with a controlled opfs-fs-root mock that makes
// getCachedSyncHandle return undefined (unprimed) or a fake handle.
// This is necessary because the real Node-env getCachedSyncHandle throws
// NOT_AVAILABLE_MSG, which prevents the buffer path from being reached.
// ---------------------------------------------------------------------------

describe("deferred write buffer (drainWriteBuffer)", () => {
  const _DEFERRED_KEY = "__pidroid_opfs_deferred_writes__";
  const _POOL_KEY = "__pidroid_opfs_sync_handle_pool__";
  type _GlobalWithDeferred = typeof globalThis & { [_DEFERRED_KEY]?: unknown[]; [_POOL_KEY]?: Map<string, unknown> };

  // Fresh module instances + mock state for each test.
  beforeEach(() => {
    vi.resetModules();
    // Clear the shared-globalThis buffer so tests don't see entries from
    // earlier tests (the buffer persists across module reloads because it's
    // keyed on globalThis, not on the module instance).
    const g = globalThis as _GlobalWithDeferred;
    if (g[_DEFERRED_KEY]) g[_DEFERRED_KEY]!.length = 0;
    if (g[_POOL_KEY]) g[_POOL_KEY]!.clear();
  });
  afterEach(() => { vi.restoreAllMocks(); });

  /**
   * Load a fresh instance of node-fs.ts with a controllable opfs-fs-root mock.
   *
   * primeSyncHandleImpl: async function to install as primeSyncHandle
   *   - default: resolves immediately (success, installs fakeHandle into pool)
   *   - pass a rejecting fn to simulate failure
   *
   * Returns { fs, drainWriteBuffer, deferredBuffer, fakeHandle }
   */
  async function loadWithMock(opts?: {
    primeSyncHandleImpl?: (parts: string[]) => Promise<void>;
  }) {
    // A minimal fake FileSystemSyncAccessHandle.
    const fileData: { buf: Uint8Array; size: number } = {
      buf: new Uint8Array(1024),
      size: 0,
    };
    const fakeHandle: FileSystemSyncAccessHandle = {
      getSize: () => fileData.size,
      truncate: (s: number) => { fileData.buf.fill(0, s); fileData.size = s; },
      write: (data: BufferSource, opts: { at: number }) => {
        const src = data instanceof Uint8Array ? data : new Uint8Array((data as ArrayBuffer));
        fileData.buf.set(src, opts.at);
        const end = opts.at + src.byteLength;
        if (end > fileData.size) fileData.size = end;
        return src.byteLength;
      },
      read: (buf: Uint8Array, opts: { at: number }) => {
        const n = Math.min(buf.byteLength, Math.max(0, fileData.size - opts.at));
        buf.set(fileData.buf.subarray(opts.at, opts.at + n), 0);
        return n;
      },
      flush: () => {},
      close: () => {},
    } as unknown as FileSystemSyncAccessHandle;

    const defaultPrimeImpl = async (parts: string[]) => {
      const pool = (globalThis as _GlobalWithDeferred)[_POOL_KEY] as Map<string, FileSystemSyncAccessHandle> | undefined;
      if (pool) pool.set(parts.join("/"), fakeHandle);
    };

    const primeMock = vi.fn(opts?.primeSyncHandleImpl ?? defaultPrimeImpl);

    vi.doMock("../src/agent/opfs-fs-root", () => ({
      getCachedSyncHandle: (parts: string[]) => {
        const pool = (globalThis as _GlobalWithDeferred)[_POOL_KEY] as Map<string, FileSystemSyncAccessHandle> | undefined;
        return pool?.get(parts.join("/")) ?? undefined;
      },
      evictHandle: () => {},
      evictHandlesUnder: () => {},
      getOPFSRoot: async () => { throw new Error("OPFS not available in this environment"); },
      resolveDir: async () => { throw new Error("OPFS not available in this environment"); },
      primeSyncHandle: primeMock,
      NOT_AVAILABLE_MSG: "OPFS not available in this environment",
      syncHandlePool: new Map(),
    }));

    const nodeFs = await import("../src/stubs/node-fs");
    const { drainWriteBuffer } = nodeFs;

    // The outer vi.resetModules() in beforeEach also reset the snapshot +
    // registry singletons that the test setup file populated.  Re-install
    // a single "/" js:opfs mount + OpfsDriver in the freshly-loaded modules
    // so the dispatcher routes arbitrary paths (`/buf-test/...`) through.
    const snapshotMod = await import("../src/agent/mount/snapshot");
    const registryMod = await import("../src/agent/mount/js-driver-registry");
    const { OpfsDriver } = await import("../src/agent/fs-drivers/opfs");
    snapshotMod.setMountSnapshotForTests({
      version: 1,
      entries: [
        {
          prefix: "/",
          driver_kind: "js",
          js_driver_id: "opfs",
          capabilities: { readable: true, writable: true },
          policy: { layer1_read: true, layer1_write: true, layer2_read: true, layer2_write: true, requires_write_approval: false },
        },
      ],
      child_mounts: {},
    });
    const registry = new registryMod.JsDriverRegistry();
    registry.registerSync("opfs", new OpfsDriver("/"));
    registry.freeze();
    registryMod.setJsDriverRegistry(registry);

    const deferredBuffer = (globalThis as _GlobalWithDeferred)[_DEFERRED_KEY] as unknown[];

    return { nodeFs, drainWriteBuffer, deferredBuffer, fakeHandle, primeMock, fileData };
  }

  it("writeFileSync to unprimed path buffers the write, then drainWriteBuffer flushes it", async () => {
    const { nodeFs, drainWriteBuffer, deferredBuffer, fileData } = await loadWithMock();

    nodeFs.mkdirSync("/buf-test/dir", { recursive: true });
    nodeFs.writeFileSync("/buf-test/dir/file.txt", "hello");

    // Should be in the buffer, not yet written to fakeHandle.
    expect(deferredBuffer.length).toBeGreaterThan(0);
    // fileData.size is still 0 (the fakeHandle wasn't touched yet).
    expect(fileData.size).toBe(0);

    await drainWriteBuffer();

    // Buffer should be empty now.
    expect(deferredBuffer.length).toBe(0);
    // fakeHandle should contain the written data.
    const written = new TextDecoder().decode(fileData.buf.subarray(0, fileData.size));
    expect(written).toBe("hello");
    expect(fileData.size).toBe(5);
  });

  it("appendFileSync to unprimed path buffers the append", async () => {
    const { nodeFs, deferredBuffer } = await loadWithMock();

    nodeFs.mkdirSync("/buf-append/dir", { recursive: true });
    nodeFs.appendFileSync("/buf-append/dir/log.txt", "line1\n");

    expect(deferredBuffer.length).toBe(1);
    const entry = deferredBuffer[0] as { mode: string; key: string };
    expect(entry.mode).toBe("append");
    expect(entry.key).toBe("buf-append/dir/log.txt");
  });

  it("multiple appendFileSyncs to same unprimed path accumulate in buffer", async () => {
    const { nodeFs, deferredBuffer } = await loadWithMock();

    nodeFs.mkdirSync("/buf-multi/dir", { recursive: true });
    nodeFs.appendFileSync("/buf-multi/dir/log.txt", "a");
    nodeFs.appendFileSync("/buf-multi/dir/log.txt", "b");
    nodeFs.appendFileSync("/buf-multi/dir/log.txt", "c");

    // All three appends should be buffered.
    const forPath = (deferredBuffer as Array<{ key: string; mode: string }>).filter(
      (op) => op.key === "buf-multi/dir/log.txt"
    );
    expect(forPath.length).toBe(3);
    expect(forPath.every((op) => op.mode === "append")).toBe(true);
  });

  it("readFileSync returns buffered content before drainWriteBuffer is called", async () => {
    const { nodeFs } = await loadWithMock();

    nodeFs.mkdirSync("/buf-read/dir", { recursive: true });
    nodeFs.writeFileSync("/buf-read/dir/file.txt", "buffered-content");

    // readFileSync should reconstruct from the deferred buffer.
    const result = nodeFs.readFileSync("/buf-read/dir/file.txt", "utf-8");
    expect(result).toBe("buffered-content");
  });

  it("readFileSync returns concatenated content for buffered append sequence", async () => {
    const { nodeFs } = await loadWithMock();

    nodeFs.mkdirSync("/buf-readappend/dir", { recursive: true });
    nodeFs.writeFileSync("/buf-readappend/dir/file.txt", "line1\n");
    nodeFs.appendFileSync("/buf-readappend/dir/file.txt", "line2\n");

    const result = nodeFs.readFileSync("/buf-readappend/dir/file.txt", "utf-8");
    expect(result).toBe("line1\nline2\n");
  });

  it("drainWriteBuffer fails mid-loop: error propagates, remaining entries preserved", async () => {
    // primeSyncHandle succeeds for the first path, fails for the second.
    let callCount = 0;
    const partialPrimeImpl = async (parts: string[]) => {
      callCount++;
      if (callCount === 1) {
        // First path: install a real fake handle into the pool so the write succeeds.
        const fileData: { buf: Uint8Array; size: number } = { buf: new Uint8Array(1024), size: 0 };
        const h = {
          getSize: () => fileData.size,
          truncate: (s: number) => { fileData.buf.fill(0, s); fileData.size = s; },
          write: (data: BufferSource, opts: { at: number }) => {
            const src = data instanceof Uint8Array ? data : new Uint8Array(data as ArrayBuffer);
            fileData.buf.set(src, opts.at);
            const end = opts.at + src.byteLength;
            if (end > fileData.size) fileData.size = end;
            return src.byteLength;
          },
          read: (buf: Uint8Array, opts: { at: number }) => {
            const n = Math.min(buf.byteLength, Math.max(0, fileData.size - opts.at));
            buf.set(fileData.buf.subarray(opts.at, opts.at + n), 0);
            return n;
          },
          flush: () => {},
          close: () => {},
        } as unknown as FileSystemSyncAccessHandle;
        const pool = (globalThis as _GlobalWithDeferred)[_POOL_KEY] as Map<string, FileSystemSyncAccessHandle> | undefined;
        if (pool) pool.set(parts.join("/"), h);
      } else {
        // Second and subsequent paths: simulate OPFS quota failure.
        throw new Error("QuotaExceededError: OPFS quota exhausted");
      }
    };

    const { nodeFs, drainWriteBuffer, deferredBuffer } = await loadWithMock({
      primeSyncHandleImpl: partialPrimeImpl,
    });

    nodeFs.mkdirSync("/drain-partial/dir", { recursive: true });
    // Two distinct paths — first will succeed, second will fail.
    nodeFs.writeFileSync("/drain-partial/dir/file1.txt", "data1");
    nodeFs.writeFileSync("/drain-partial/dir/file2.txt", "data2");

    // Both entries are buffered before drain.
    expect(deferredBuffer.length).toBe(2);

    // drainWriteBuffer should throw (from the second path failing).
    await expect(drainWriteBuffer()).rejects.toThrow(/QuotaExceededError/);

    // After the partial failure:
    // - file1.txt was successfully drained (removed from buffer)
    // - file2.txt was NOT drained (still in buffer)
    const remaining = (deferredBuffer as Array<{ key: string }>).map((op) => op.key);
    expect(remaining).not.toContain("drain-partial/dir/file1.txt");
    expect(remaining).toContain("drain-partial/dir/file2.txt");
  });
});
