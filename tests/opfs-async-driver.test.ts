// tests/opfs-async-driver.test.ts
//
// AsyncOpfsDriver — the layer-2 async face of an OPFS mount. It wraps a sync
// OpfsDriver, priming the OPFS sync handle before I/O and delegating to the
// sync methods.
//
// In vitest's Node env there is no real OPFS: `getCachedSyncHandle` in
// `../src/agent/opfs-fs-root` throws unconditionally (isOpfsEnv === false),
// so exercising the I/O path requires mocking that module — mirrors the
// `loadWithMock` pattern in tests/opfs-driver.test.ts and
// tests/node-fs-opfs.test.ts.
//
// Two scenarios are covered:
//   1. OPFS available — primeSyncHandle installs a real fake sync handle;
//      AsyncOpfsDriver primes it and I/O goes through the handle.
//   2. OPFS unavailable (the actual node/vitest situation) — primeSyncHandle
//      rejects. AsyncOpfsDriver's best-effort catch swallows that, and the
//      underlying sync driver's deferred-write buffer + shadow tree still
//      produce a correct read-back.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const ctx = {};

describe("AsyncOpfsDriver", () => {
  const _DEFERRED_KEY = "__pidroid_opfs_deferred_writes__";
  const _POOL_KEY = "__pidroid_opfs_sync_handle_pool__";
  type GlobalWithState = typeof globalThis & {
    [_DEFERRED_KEY]?: unknown[];
    [_POOL_KEY]?: Map<string, FileSystemSyncAccessHandle>;
  };

  beforeEach(() => {
    vi.resetModules();
    const g = globalThis as GlobalWithState;
    if (g[_DEFERRED_KEY]) g[_DEFERRED_KEY]!.length = 0;
    if (g[_POOL_KEY]) g[_POOL_KEY]!.clear();
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });

  /** Fake FileSystemSyncAccessHandle backed by an in-memory buffer. */
  function makeHandle(): FileSystemSyncAccessHandle {
    const data = { buf: new Uint8Array(1024), size: 0 };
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
  }

  it("primes the handle then round-trips writeFile/readFile/exists/stat/readdir/unlink through it", async () => {
    const primeMock = vi.fn(async (parts: string[]) => {
      const pool = (globalThis as GlobalWithState)[_POOL_KEY]!;
      if (!pool.has(parts.join("/"))) pool.set(parts.join("/"), makeHandle());
    });

    vi.doMock("../src/agent/opfs-fs-root", () => ({
      getCachedSyncHandle: (parts: string[]) =>
        (globalThis as GlobalWithState)[_POOL_KEY]?.get(parts.join("/")),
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

    const { OpfsDriver } = await import("../src/agent/fs-drivers/opfs");
    const { AsyncOpfsDriver } = await import("../src/agent/fs-drivers/opfs-async");

    const sync = new OpfsDriver("/home/user/.pi/resources");
    const drv = new AsyncOpfsDriver("/home/user/.pi/resources", sync);

    await drv.mkdir("extensions", ctx);
    await drv.writeFile("extensions/x.js", new TextEncoder().encode("hello"), ctx);
    expect(primeMock).toHaveBeenCalledWith([
      "home",
      "user",
      ".pi",
      "resources",
      "extensions",
      "x.js",
    ]);

    const back = await drv.readFile("extensions/x.js", ctx);
    expect(new TextDecoder().decode(back)).toBe("hello");
    expect(await drv.exists("extensions/x.js", ctx)).toBe(true);

    const stat = await drv.stat("extensions/x.js", ctx);
    expect(stat.is_file).toBe(true);
    expect(stat.size).toBe(5);

    const entries = await drv.readdir("extensions", ctx);
    expect(entries.map((e) => e.name)).toEqual(["x.js"]);

    await drv.unlink("extensions/x.js", ctx);
    expect(await drv.exists("extensions/x.js", ctx)).toBe(false);
  });

  it("falls back to the deferred-write/shadow path when priming is unavailable (node/vitest env)", async () => {
    vi.doMock("../src/agent/opfs-fs-root", () => ({
      getCachedSyncHandle: () => undefined,
      evictHandle: () => {},
      evictHandlesUnder: () => {},
      getOPFSRoot: async () => {
        throw new Error("OPFS not available in this environment");
      },
      resolveDir: async () => {
        throw new Error("OPFS not available in this environment");
      },
      primeSyncHandle: async () => {
        throw new Error("OPFS not available in this environment");
      },
      NOT_AVAILABLE_MSG: "OPFS not available in this environment",
      syncHandlePool: new Map(),
    }));

    const { OpfsDriver } = await import("../src/agent/fs-drivers/opfs");
    const { AsyncOpfsDriver } = await import("../src/agent/fs-drivers/opfs-async");

    const sync = new OpfsDriver("/home/user/.pi/resources");
    const drv = new AsyncOpfsDriver("/home/user/.pi/resources", sync);

    // Priming fails (no real OPFS in this env), but AsyncOpfsDriver's
    // best-effort catch means writeFile must not throw.
    await expect(
      drv.writeFile("extensions/x.js", new TextEncoder().encode("hello"), ctx),
    ).resolves.toBeUndefined();

    // Read-back reconstructs from the sync driver's deferred-write buffer.
    const back = await drv.readFile("extensions/x.js", ctx);
    expect(new TextDecoder().decode(back)).toBe("hello");
    expect(await drv.exists("extensions/x.js", ctx)).toBe(true);
  });
});
