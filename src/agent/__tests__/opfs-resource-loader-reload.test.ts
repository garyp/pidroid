/**
 * Unit tests for OPFSResourceLoader.reload().
 *
 * Task 2 (Extension Authoring Phase 4): upstream `AgentSession.reload()`
 * calls `resourceLoader.reload()` then rebuilds the extension runner from
 * `getExtensions()`. Before this task, `reload()` was a no-op, so that
 * rebuild would use the stale cached `_extensionsResult`. These tests prove
 * `reload()` re-runs `loadExtensionsAsync()` for the last-loaded cwd and
 * picks up a newly-written bundle, and that calling it before any load is a
 * safe no-op.
 *
 * Harness copied verbatim from
 * src/agent/__tests__/opfs-resource-loader-extensions.test.ts (in-memory
 * node-fs mock + mocked pi-coding-agent extension loader subpath) so this
 * suite exercises the exact same code paths as the sibling extensions suite.
 */
import { describe, it, expect, beforeEach, vi } from "vitest";
import type { LoadExtensionsResult } from "@earendil-works/pi-coding-agent";

// ---------------------------------------------------------------------------
// In-memory filesystem mock — mirrors opfs-resource-loader-extensions.test.ts
// ---------------------------------------------------------------------------

const memFs = new Map<string, string | null>();

function resetMemFs(): void {
  memFs.clear();
}

function memMkdir(path: string): void {
  const parts = path.replace(/^\/+/, "").split("/").filter(Boolean);
  for (let i = 1; i <= parts.length; i++) {
    const p = "/" + parts.slice(0, i).join("/");
    if (!memFs.has(p)) memFs.set(p, null);
  }
}

function memWriteFile(path: string, content: string): void {
  const parent = path.substring(0, path.lastIndexOf("/")) || "/";
  memMkdir(parent);
  memFs.set(path, content);
}

vi.mock("../../stubs/node-fs", () => ({
  existsSync: vi.fn((path: string) => memFs.has(path)),
  readFileSync: vi.fn((path: string, _opts?: unknown) => {
    const content = memFs.get(path);
    if (content === undefined || content === null) {
      throw new Error(`ENOENT: no such file or directory, open '${path}'`);
    }
    return content;
  }),
  readdirSync: vi.fn((path: string) => {
    if (!memFs.has(path)) {
      throw new Error(`ENOENT: no such file or directory, scandir '${path}'`);
    }
    const prefix = path.endsWith("/") ? path : path + "/";
    const children = new Set<string>();
    for (const key of memFs.keys()) {
      if (key.startsWith(prefix)) {
        const rest = key.slice(prefix.length);
        const firstSegment = rest.split("/")[0];
        if (firstSegment) children.add(firstSegment);
      }
    }
    return Array.from(children);
  }),
  mkdirSync: vi.fn((path: string, _opts?: unknown) => memMkdir(path)),
  writeFileSync: vi.fn((path: string, content: string) => memWriteFile(path, content)),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@earendil-works/pi-coding-agent/dist/core/extensions/loader.js", () => ({
  loadExtensionFromFactory: vi.fn(),
}));

// Import AFTER mocks are set up
import { OPFSResourceLoader } from "../opfs-resource-loader";
// @ts-ignore — deep subpath not in package exports map; Vite alias resolves it
import * as extensionLoader from "@earendil-works/pi-coding-agent/dist/core/extensions/loader.js";

const approveAllPin = async (): Promise<{ approved: boolean; capabilities: string[] }> => ({
  approved: true,
  capabilities: [],
});

/** Create a minimal fake Extension object (the real shape from types.d.ts). */
function fakeExtension(path: string): LoadExtensionsResult["extensions"][number] {
  return {
    path,
    resolvedPath: path,
    sourceInfo: {
      path,
      scope: "user" as const,
      origin: "top-level" as const,
      source: "local",
    },
    handlers: new Map(),
    tools: new Map(),
    messageRenderers: new Map(),
    commands: new Map(),
    flags: new Map(),
    shortcuts: new Map(),
  } as unknown as LoadExtensionsResult["extensions"][number];
}

describe("OPFSResourceLoader.reload()", () => {
  let mockLoadExt: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    resetMemFs();
    mockLoadExt = vi.mocked(extensionLoader.loadExtensionFromFactory);
    mockLoadExt.mockReset();
  });

  it("reload() re-runs loadExtensionsAsync and picks up a newly-added pinned bundle", async () => {
    memWriteFile(
      "/resources/extensions/early.js",
      "module.exports = function(pi) {};",
    );
    const fakeEarly = fakeExtension("/resources/extensions/early.js");
    mockLoadExt.mockResolvedValueOnce(fakeEarly);

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    await loader.loadExtensionsAsync("/");

    expect(loader.getExtensions().extensions.map((e) => e.path)).not.toContain(
      "/resources/extensions/late.js",
    );

    // A new bundle is written to OPFS after the initial load — simulating an
    // extension install that happens between loads.
    memWriteFile(
      "/resources/extensions/late.js",
      "module.exports = function(pi) {};",
    );
    const fakeLate = fakeExtension("/resources/extensions/late.js");
    // reload() re-runs loadExtensionsAsync, which re-reads BOTH bundles from
    // OPFS, so both loadExtensionFromFactory calls happen again.
    mockLoadExt.mockResolvedValueOnce(fakeEarly).mockResolvedValueOnce(fakeLate);

    await loader.reload();

    const paths = loader.getExtensions().extensions.map((e) => e.path);
    expect(paths).toContain("/resources/extensions/late.js");
    expect(paths).toContain("/resources/extensions/early.js");
  });

  it("reload() before first load is a no-op (no cwd known yet)", async () => {
    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    await expect(loader.reload()).resolves.toBeUndefined();
    // No cwd was ever recorded, so loadExtensionsAsync was never invoked —
    // the extension loader mock was never called and getExtensions() still
    // reports the pre-load empty result.
    expect(mockLoadExt).not.toHaveBeenCalled();
    expect(loader.getExtensions().extensions).toHaveLength(0);
  });
});
