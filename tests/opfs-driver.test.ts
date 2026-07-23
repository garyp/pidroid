// Tests for OpfsDriver — the Plan B sync JS driver wrapping node-fs.ts.
//
// In vitest's Node env, OPFS is unavailable: shadow-tree ops (existsSync,
// mkdirSync, readdirSync, statSync, unlinkSync) work directly against the
// in-memory shadow tree, but I/O ops (read/write/append) require a primed
// OPFS sync handle which doesn't exist.  We mirror the strategy of
// tests/node-fs-opfs.test.ts: use vi.doMock to provide a fake handle pool
// for tests that exercise the I/O path.
//
// The driver under test is a thin wrapper over node-fs.ts that prepends a
// mount prefix to rel-paths.  The tests focus on verifying that wrapping
// is correct — same data goes in/out, errors propagate, prefix normalization
// works for both root and non-root mounts.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { OpfsDriver } from "../src/agent/fs-drivers/opfs";
import {
  existsSync,
  mkdirSync,
  readdirSync as nfReaddirSync,
  unlinkSync,
} from "../src/stubs/node-fs";

const ctx = {};

// ---------------------------------------------------------------------------
// Shadow-tree-only ops (Node env, no OPFS handle required)
// ---------------------------------------------------------------------------

describe("OpfsDriver (shadow-tree ops)", () => {
  it("constructor rejects relative mount prefixes", () => {
    expect(() => new OpfsDriver("home/user/.pi")).toThrow(/must be absolute/);
  });

  it("existsSync returns false for missing files", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/exists");
    expect(drv.existsSync("missing.txt", ctx)).toBe(false);
  });

  it("mkdirSync creates the directory under the mount prefix", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/mkdir");
    drv.mkdirSync("a/b/c", ctx);
    // Verify via raw node-fs.ts existsSync at the joined path.
    expect(existsSync("/opfs-test-shadow/mkdir/a/b/c")).toBe(true);
    expect(existsSync("/opfs-test-shadow/mkdir/a/b")).toBe(true);
    // Also via the driver itself.
    expect(drv.existsSync("a/b/c", ctx)).toBe(true);
    expect(drv.existsSync("a/b", ctx)).toBe(true);
  });

  it("readdirSync returns DirEntry[] with is_file / is_dir flags", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/readdir");
    drv.mkdirSync("parent", ctx);
    drv.mkdirSync("parent/sub1", ctx);
    drv.mkdirSync("parent/sub2", ctx);
    const entries = drv.readdirSync("parent", ctx);
    const names = entries.map((e) => e.name).sort();
    expect(names).toEqual(["sub1", "sub2"]);
    for (const e of entries) {
      expect(e.is_dir).toBe(true);
      expect(e.is_file).toBe(false);
    }
  });

  it("statSync on a directory returns is_dir=true with mtime", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/stat");
    drv.mkdirSync("dir", ctx);
    const s = drv.statSync("dir", ctx);
    expect(s.is_dir).toBe(true);
    expect(s.is_file).toBe(false);
    expect(s.size).toBe(0);
    expect(typeof s.modified_ms).toBe("number");
    expect(s.modified_ms!).toBeGreaterThan(0);
  });

  it("statSync throws ENOENT for missing path", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/stat-missing");
    expect(() => drv.statSync("nope", ctx)).toThrow(/ENOENT/);
  });

  it("unlinkSync removes the entry from the shadow tree", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/unlink");
    drv.mkdirSync("victim", ctx);
    expect(drv.existsSync("victim", ctx)).toBe(true);
    drv.unlinkSync("victim", ctx);
    expect(drv.existsSync("victim", ctx)).toBe(false);
  });

  it("rmSync recursive removes a subtree", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/rmrec");
    drv.mkdirSync("a/b/c", ctx);
    expect(drv.existsSync("a/b/c", ctx)).toBe(true);
    drv.rmSync("a", { recursive: true });
    expect(drv.existsSync("a", ctx)).toBe(false);
  });

  it("realpathSyncOf is identity over the joined path", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/realpath");
    expect(drv.realpathSyncOf("foo.txt")).toBe("/opfs-test-shadow/realpath/foo.txt");
    expect(drv.realpathSyncOf("")).toBe("/opfs-test-shadow/realpath");
  });

  it("driver advertises js:opfs kind and readable/writable capabilities", () => {
    const drv = new OpfsDriver("/opfs-test-shadow/caps");
    expect(drv.kind).toBe("js:opfs");
    expect(drv.capabilities).toEqual({ readable: true, writable: true });
  });

  it("path joining handles root '/' mount correctly", () => {
    const drv = new OpfsDriver("/");
    drv.mkdirSync("root-test-dir", ctx);
    expect(existsSync("/root-test-dir")).toBe(true);
    // Cleanup so we don't pollute the global shadow tree for other tests.
    unlinkSync("/root-test-dir");
  });
});

// ---------------------------------------------------------------------------
// I/O ops with a mocked OPFS handle pool (write/read/append round-trips)
//
// Mirrors the loadWithMock pattern in tests/node-fs-opfs.test.ts so we can
// exercise the OPFS handle-pool code path in Node env.  After vi.doMock,
// we re-import both node-fs.ts and the driver so they share the mocked
// globalThis-keyed handle pool.
// ---------------------------------------------------------------------------

describe("OpfsDriver (I/O ops with mocked OPFS pool)", () => {
  const _DEFERRED_KEY = "__pidroid_opfs_deferred_writes__";
  const _POOL_KEY = "__pidroid_opfs_sync_handle_pool__";
  type _GlobalWithDeferred = typeof globalThis & {
    [_DEFERRED_KEY]?: unknown[];
    [_POOL_KEY]?: Map<string, FileSystemSyncAccessHandle>;
  };

  beforeEach(() => {
    vi.resetModules();
    const g = globalThis as _GlobalWithDeferred;
    if (g[_DEFERRED_KEY]) g[_DEFERRED_KEY]!.length = 0;
    if (g[_POOL_KEY]) g[_POOL_KEY]!.clear();
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });

  /**
   * Load fresh node-fs.ts + OpfsDriver instances backed by a controllable
   * OPFS handle-pool mock.  Returns the driver constructor plus a default
   * prime helper that installs a fake sync handle for the given path-parts.
   */
  async function loadWithMock() {
    const fileData = new Map<string, { buf: Uint8Array; size: number }>();
    const makeHandle = (key: string): FileSystemSyncAccessHandle => {
      const data = { buf: new Uint8Array(1024), size: 0 };
      fileData.set(key, data);
      return {
        getSize: () => data.size,
        truncate: (s: number) => {
          data.buf.fill(0, s);
          data.size = s;
        },
        write: (src: BufferSource, opts: { at: number }) => {
          const bytes = src instanceof Uint8Array ? src : new Uint8Array(src as ArrayBuffer);
          data.buf.set(bytes, opts.at);
          const end = opts.at + bytes.byteLength;
          if (end > data.size) data.size = end;
          return bytes.byteLength;
        },
        read: (buf: Uint8Array, opts: { at: number }) => {
          const n = Math.min(buf.byteLength, Math.max(0, data.size - opts.at));
          buf.set(data.buf.subarray(opts.at, opts.at + n), 0);
          return n;
        },
        flush: () => {},
        close: () => {},
      } as unknown as FileSystemSyncAccessHandle;
    };

    const primeMock = vi.fn(async (parts: string[]) => {
      const pool = (globalThis as _GlobalWithDeferred)[_POOL_KEY] as
        | Map<string, FileSystemSyncAccessHandle>
        | undefined;
      const key = parts.join("/");
      if (pool && !pool.has(key)) pool.set(key, makeHandle(key));
    });

    vi.doMock("../src/agent/opfs-fs-root", () => ({
      getCachedSyncHandle: (parts: string[]) => {
        const pool = (globalThis as _GlobalWithDeferred)[_POOL_KEY] as
          | Map<string, FileSystemSyncAccessHandle>
          | undefined;
        return pool?.get(parts.join("/"));
      },
      evictHandle: () => {},
      evictHandlesUnder: () => {},
      getOPFSRoot: async () => {
        throw new Error("OPFS not available in this environment");
      },
      resolveDir: async () => {
        throw new Error("OPFS not available in this environment");
      },
      primeSyncHandle: primeMock,
      NOT_AVAILABLE_MSG: "OPFS not available in this environment",
      syncHandlePool: new Map(),
    }));

    // Re-import both modules AFTER doMock so they bind to the mocked
    // opfs-fs-root.  Both modules must come from the same fresh module
    // graph; importing the driver alone would not re-import its
    // transitive node-fs.ts dependency.
    const nodeFs = await import("../src/stubs/node-fs");
    const { OpfsDriver: FreshOpfsDriver } = await import("../src/agent/fs-drivers/opfs");

    // The outer vi.resetModules() in beforeEach also reset the snapshot +
    // registry singletons that the setup file populated.  Re-install a
    // root mount + OpfsDriver in the freshly-loaded modules so the
    // dispatcher in nodeFs has somewhere to route arbitrary paths
    // (`/home/user/.pi/...`) through.
    const snapshotMod = await import("../src/agent/mount/snapshot");
    const registryMod = await import("../src/agent/mount/js-driver-registry");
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
    registry.registerSync("opfs", new FreshOpfsDriver("/"));
    registry.freeze();
    registryMod.setJsDriverRegistry(registry);

    return { nodeFs, OpfsDriver: FreshOpfsDriver, primeMock };
  }

  it("writeFileSync + readFileSync round-trips a file under the mount", async () => {
    const { nodeFs, OpfsDriver: Drv, primeMock } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");

    // Ensure the parent shadow dir exists so existsSync of intermediate paths
    // would succeed if anything checks.
    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });
    // Prime the handle for the full OPFS path the driver computes.
    await primeMock(["home", "user", ".pi", "round-trip.txt"]);

    drv.writeFileSync("round-trip.txt", new TextEncoder().encode("hello-driver"), ctx);
    const buf = drv.readFileSync("round-trip.txt", ctx);
    expect(new TextDecoder().decode(buf)).toBe("hello-driver");
  });

  it("appendFileSync extends an existing file (round-trip via deferred buffer)", async () => {
    const { nodeFs, OpfsDriver: Drv } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");

    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });
    // Don't prime — exercise the deferred-write buffer path.  Both ops
    // get buffered, and readFileSync reconstructs from the buffer.
    drv.writeFileSync("log.txt", new TextEncoder().encode("a"), ctx);
    drv.appendFileSync("log.txt", new TextEncoder().encode("b"));
    drv.appendFileSync("log.txt", "c"); // string overload

    const buf = drv.readFileSync("log.txt", ctx);
    expect(new TextDecoder().decode(buf)).toBe("abc");
  });

  it("writeFileSync at a non-root mount routes to the correct OPFS path", async () => {
    const { nodeFs, OpfsDriver: Drv } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");

    nodeFs.mkdirSync("/home/user/.pi/settings", { recursive: true });
    drv.writeFileSync("settings/global.json", new TextEncoder().encode("{}"), ctx);

    // The write must be visible at the joined absolute path (verifies
    // the prefix-join wiring) — not at the bare rel path.
    expect(nodeFs.existsSync("/home/user/.pi/settings/global.json")).toBe(true);
    expect(nodeFs.existsSync("/settings/global.json")).toBe(false);
  });

  it("statSync on a written file reports is_file=true with the byte size", async () => {
    const { nodeFs, OpfsDriver: Drv } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");

    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });
    drv.writeFileSync("size.txt", new TextEncoder().encode("12345"), ctx);

    const s = drv.statSync("size.txt", ctx);
    expect(s.is_file).toBe(true);
    expect(s.is_dir).toBe(false);
    expect(s.size).toBe(5);
  });

  it("readdirSync returns mixed file + dir DirEntries with sizes", async () => {
    const { nodeFs, OpfsDriver: Drv } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");

    nodeFs.mkdirSync("/home/user/.pi/mix", { recursive: true });
    drv.writeFileSync("mix/a.txt", new TextEncoder().encode("AA"), ctx);
    drv.mkdirSync("mix/subdir", ctx);

    const entries = drv.readdirSync("mix", ctx);
    const byName = new Map(entries.map((e) => [e.name, e]));
    expect(byName.get("a.txt")).toMatchObject({ is_file: true, is_dir: false, size: 2 });
    expect(byName.get("subdir")).toMatchObject({ is_file: false, is_dir: true });
  });

  // -------------------------------------------------------------------------
  // fd-based openSync/writeSync/closeSync — pi-coding-agent 0.80.10's
  // SessionManager._rewriteFile()/_persist() open a session file with
  // openSync(path, "w"/"wx") and loop writeSync(fd, line) per entry. When the
  // target is a brand-new file created by createBranchedSession() (fork), the
  // OPFS handle isn't primed yet — the fork case that motivated this fix.
  // -------------------------------------------------------------------------

  it("openSync + writeSync round-trips through a primed handle (no deferral)", async () => {
    const { nodeFs, OpfsDriver: Drv, primeMock } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");
    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });
    await primeMock(["home", "user", ".pi", "primed.jsonl"]);

    const fd = drv.openSync("primed.jsonl", "w");
    drv.writeSync(fd, "line1\n");
    drv.writeSync(fd, "line2\n");
    drv.closeSync(fd);

    const buf = drv.readFileSync("primed.jsonl", ctx);
    expect(new TextDecoder().decode(buf)).toBe("line1\nline2\n");
  });

  it("openSync('w') + writeSync buffers to the deferred queue when unprimed, and drainWriteBuffer flushes it", async () => {
    const { nodeFs, OpfsDriver: Drv, primeMock } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");
    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });

    // Don't prime before opening — mirrors _rewriteFile() racing ahead of
    // pi-rpc-server.ts's post-fork primeOpfsFile() call.
    const fd = drv.openSync("forked.jsonl", "w");
    drv.writeSync(fd, "header\n");
    drv.writeSync(fd, "entry\n");
    drv.closeSync(fd);

    // Reads immediately after (still unprimed) reconstruct from the deferred
    // buffer, matching SessionManager.open() reading its own just-written file.
    const bufBeforeDrain = drv.readFileSync("forked.jsonl", ctx);
    expect(new TextDecoder().decode(bufBeforeDrain)).toBe("header\nentry\n");

    // Once primed and drained, the same content is durably in the handle.
    await primeMock(["home", "user", ".pi", "forked.jsonl"]);
    await nodeFs.drainWriteBuffer();
    const bufAfterDrain = drv.readFileSync("forked.jsonl", ctx);
    expect(new TextDecoder().decode(bufAfterDrain)).toBe("header\nentry\n");
  });

  it("openSync('w') unprimed + no writeSync still truncates to empty on drain (Node O_TRUNC semantics)", async () => {
    const { nodeFs, OpfsDriver: Drv, primeMock } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");
    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });

    // Pre-existing content, then re-open with "w" and close without writing.
    await primeMock(["home", "user", ".pi", "truncate-only.jsonl"]);
    drv.writeFileSync("truncate-only.jsonl", new TextEncoder().encode("stale"), ctx);

    // Evict the handle from the mock pool to force the unprimed path, then
    // re-open for write and close immediately.
    const g = globalThis as unknown as { [_POOL_KEY]?: Map<string, unknown> };
    g[_POOL_KEY]?.delete(["home", "user", ".pi", "truncate-only.jsonl"].join("/"));

    const fd = drv.openSync("truncate-only.jsonl", "w");
    drv.closeSync(fd);

    const buf = drv.readFileSync("truncate-only.jsonl", ctx);
    expect(new TextDecoder().decode(buf)).toBe("");
  });

  it("writeSync on an fd not opened for write throws when unprimed (fail fast, no silent buffering)", async () => {
    const { nodeFs, OpfsDriver: Drv } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");
    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });

    const fd = drv.openSync("readonly.jsonl", "r");
    expect(() => drv.writeSync(fd, "oops")).toThrow(/OPFS handle not primed/);
  });

  // The boot walk no longer pre-opens sync handles (handle-priming
  // separation). A file the walk recorded in the shadow tree — present for
  // existsSync/statSync — has no pooled handle and no deferred writes, so a
  // read of it MUST throw rather than silently succeed. This guards against
  // reintroducing a walk-priming dependency.
  it("readFileSync throws 'not primed' for a shadow-tree file that was never primed or written this session", async () => {
    const { nodeFs, OpfsDriver: Drv } = await loadWithMock();
    const drv = new Drv("/home/user/.pi");
    nodeFs.mkdirSync("/home/user/.pi", { recursive: true });

    const { shadowSetFile } = await import("../src/agent/fs-drivers/opfs-state");
    shadowSetFile(["home", "user", ".pi", "prior.txt"], 12);

    expect(drv.existsSync("prior.txt", ctx)).toBe(true);
    expect(() => drv.readFileSync("prior.txt", ctx)).toThrow(/OPFS handle not primed/);
  });
});

// ---------------------------------------------------------------------------
// Regression guard: importing OpfsDriver doesn't break node-fs.ts
// ---------------------------------------------------------------------------

describe("OpfsDriver doesn't disturb node-fs.ts shadow tree", () => {
  it("entries created via node-fs.ts are visible to the driver and vice versa", () => {
    const drv = new OpfsDriver("/opfs-mix");
    mkdirSync("/opfs-mix/from-nodefs", { recursive: true });
    drv.mkdirSync("from-driver", ctx);
    const names = nfReaddirSync("/opfs-mix").sort();
    expect(names).toEqual(["from-driver", "from-nodefs"]);
  });
});
