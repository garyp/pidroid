// Tests for the OPFS handle-priming separation
// (docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md).
//
// Two behavioural contracts are asserted here:
//
//   1. The boot walk (initOPFSStub → populateShadow) populates the in-memory
//      shadow tree for metadata correctness but NO LONGER pre-opens a sync
//      handle for every file. Priming is now the caller's responsibility.
//
//   2. OPFSResourceLoader.loadExtensionsAsync() primes the OPFS sync handles
//      for the resource files that its synchronous getters (getSkills, …)
//      read, so a file written in a PREVIOUS session is readable without the
//      walk acting as a silent priming safety net.
//
// Both run in vitest's Node env, so real OPFS I/O is not exercised — the
// opfs-fs-root sync-handle pool is mocked (mirroring tests/opfs-driver.test.ts
// and tests/node-fs-opfs.test.ts).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// ---------------------------------------------------------------------------
// 1. Boot walk populates the shadow tree WITHOUT priming handles
// ---------------------------------------------------------------------------

describe("initOPFSStub walk (handle priming separation)", () => {
  const origNavigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, "navigator");

  const stubNavigator = (value: unknown) => {
    Object.defineProperty(globalThis, "navigator", {
      value,
      configurable: true,
      writable: true,
    });
  };

  beforeEach(() => {
    vi.resetModules();
  });
  afterEach(() => {
    vi.restoreAllMocks();
    if (origNavigatorDescriptor) {
      Object.defineProperty(globalThis, "navigator", origNavigatorDescriptor);
    } else {
      delete (globalThis as unknown as { navigator?: unknown }).navigator;
    }
  });

  it("populates the shadow tree from the OPFS walk WITHOUT priming any sync handles", async () => {
    const primeSpy = vi.fn(async () => {});

    // A minimal fake OPFS tree: one directory containing one file.
    const fileHandle = {
      kind: "file" as const,
      getFile: async () => ({ size: 5, lastModified: 123 }),
    };
    const rootDir = {
      kind: "directory" as const,
      async *[Symbol.asyncIterator]() {
        yield ["prior-session.txt", fileHandle] as [string, unknown];
      },
    };

    vi.doMock("../src/agent/opfs-fs-root", () => ({
      getOPFSRoot: async () => rootDir,
      getCachedSyncHandle: () => undefined,
      primeSyncHandle: primeSpy,
      evictHandle: () => {},
      evictHandlesUnder: () => {},
      resolveDir: async () => {
        throw new Error("OPFS not available in this environment");
      },
      NOT_AVAILABLE_MSG: "OPFS not available in this environment",
      syncHandlePool: new Map(),
    }));

    // Stub navigator.storage so initOPFSStub doesn't short-circuit as a
    // Node-env no-op and actually walks the (mocked) root.
    stubNavigator({ storage: { getDirectory: async () => rootDir } });

    const { initOPFSStub, shadowLookup } = await import("../src/agent/fs-drivers/opfs-state");
    await initOPFSStub();

    // Shadow metadata is populated — existsSync / statSync / readdirSync stay
    // correct for the walked file.
    const entry = shadowLookup(["prior-session.txt"]);
    expect(entry).toBeDefined();
    expect(entry?.kind).toBe("file");

    // …but the walk did NOT pre-open a sync handle. It is no longer a priming
    // safety net; reads of prior-session files must prime explicitly.
    expect(primeSpy).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// 2. OPFSResourceLoader primes resource handles in loadExtensionsAsync
// ---------------------------------------------------------------------------

describe("OPFSResourceLoader primes resource handles ahead of the sync getters", () => {
  const _POOL_KEY = "__pidroid_opfs_sync_handle_pool__";
  type PoolGlobal = typeof globalThis & {
    [_POOL_KEY]?: Map<string, FileSystemSyncAccessHandle>;
  };

  beforeEach(() => {
    vi.resetModules();
    const pool = (globalThis as PoolGlobal)[_POOL_KEY];
    if (pool) pool.clear();
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });

  async function setup() {
    const makeHandle = (): FileSystemSyncAccessHandle => {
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
    };

    const primeMock = vi.fn(async (parts: string[]) => {
      const pool = (globalThis as PoolGlobal)[_POOL_KEY];
      const key = parts.join("/");
      if (pool && !pool.has(key)) pool.set(key, makeHandle());
    });

    vi.doMock("../src/agent/opfs-fs-root", () => ({
      getCachedSyncHandle: (parts: string[]) =>
        (globalThis as PoolGlobal)[_POOL_KEY]?.get(parts.join("/")),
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

    // Re-import the module graph AFTER doMock so node-fs / OpfsDriver bind to
    // the mocked pool, and re-install a "/" js:opfs mount so the dispatcher
    // routes arbitrary paths through the driver.
    const nodeFs = await import("../src/stubs/node-fs");
    const { OpfsDriver } = await import("../src/agent/fs-drivers/opfs");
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
        },
      ],
      child_mounts: {},
    });
    const registry = new registryMod.JsDriverRegistry();
    registry.registerSync("opfs", new OpfsDriver("/"));
    registry.freeze();
    registryMod.setJsDriverRegistry(registry);

    const { OPFSResourceLoader } = await import("../src/agent/opfs-resource-loader");
    const { shadowSetFile } = await import("../src/agent/fs-drivers/opfs-state");
    return { nodeFs, OPFSResourceLoader, shadowSetFile };
  }

  it("primes a prior-session SKILL.md so getSkills reads it instead of throwing 'not primed'", async () => {
    const { nodeFs, OPFSResourceLoader, shadowSetFile } = await setup();
    const root = "/home/user/.pi/resources";

    // Simulate a skill written in a PREVIOUS session: present in the shadow
    // tree (as the boot walk leaves it) but never primed and never written
    // this session.
    nodeFs.mkdirSync(`${root}/skills/demo`, { recursive: true });
    shadowSetFile(["home", "user", ".pi", "resources", "skills", "demo", "SKILL.md"], 10);

    const loader = new OPFSResourceLoader(root);
    // loadExtensionsAsync must prime the resource tree so the later sync
    // getters find pooled handles. Without it, getSkills' readFileSync throws
    // "not primed", the skill is dropped, and an error diagnostic is emitted.
    await loader.loadExtensionsAsync("/home/user");

    const { skills, diagnostics } = loader.getSkills();
    expect(skills.map((s) => s.name)).toContain("demo");
    expect(diagnostics.some((d) => /not primed/.test(d.message))).toBe(false);
  });

  it("primes prompts, themes, and AGENTS.md so their getters don't throw 'not primed'", async () => {
    const { nodeFs, OPFSResourceLoader, shadowSetFile } = await setup();
    const root = "/home/user/.pi/resources";

    // Prior-session resource files across the remaining getter categories.
    nodeFs.mkdirSync(`${root}/prompts`, { recursive: true });
    shadowSetFile(["home", "user", ".pi", "resources", "prompts", "greet.md"], 8);
    nodeFs.mkdirSync(`${root}/themes`, { recursive: true });
    shadowSetFile(["home", "user", ".pi", "resources", "themes", "dark.json"], 8);
    shadowSetFile(["home", "user", ".pi", "resources", "AGENTS.md"], 8);

    const loader = new OPFSResourceLoader(root);
    await loader.loadExtensionsAsync("/home/user");

    // getPrompts reads the .md via the primed handle (no not-primed diagnostic).
    const { prompts, diagnostics: promptDiags } = loader.getPrompts();
    expect(prompts.map((p) => p.name)).toContain("greet");
    expect(promptDiags.some((d) => /not primed/.test(d.message))).toBe(false);

    // getThemes reads via loadThemeFromPath; empty JSON fails to parse, but the
    // read itself must NOT throw "not primed".
    const { diagnostics: themeDiags } = loader.getThemes();
    expect(themeDiags.some((d) => /not primed/.test(d.message))).toBe(false);

    // getAgentsFiles has no try/catch — an unprimed read would throw straight
    // out of it. Priming makes it return the entry cleanly.
    expect(() => loader.getAgentsFiles()).not.toThrow();
    expect(loader.getAgentsFiles().agentsFiles.map((f) => f.path)).toContain(`${root}/AGENTS.md`);
  });
});
