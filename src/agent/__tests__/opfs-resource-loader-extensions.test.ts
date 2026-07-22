/**
 * Unit tests for OPFSResourceLoader.loadExtensionsAsync().
 *
 * Tests run in vitest's Node environment where OPFS is not available.
 * node-fs is mocked with an in-memory Map, and the pi-coding-agent loader
 * subpath is mocked to exercise per-extension error isolation without
 * pulling in Node.js-only jiti/createRequire code.
 */
import { describe, it, expect, beforeEach, vi } from "vitest";
import type { LoadExtensionsResult } from "@earendil-works/pi-coding-agent";

// ---------------------------------------------------------------------------
// In-memory filesystem mock — mirrors the pattern in opfs-resource-loader.test.ts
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

// ---------------------------------------------------------------------------
// Mock the pi-coding-agent extension loader subpath.
//
// loadExtensionFromFactory is imported via a @ts-ignore deep path in
// opfs-resource-loader.ts. We mock it here so tests don't pull in jiti/Node.js
// dependencies and to control its behaviour per test.
//
// NOTE: vi.mock factory is hoisted; the mock fn must be created inside the
// factory. We expose it via the module so tests can configure it.
// ---------------------------------------------------------------------------

vi.mock("@earendil-works/pi-coding-agent/dist/core/extensions/loader.js", () => ({
  loadExtensionFromFactory: vi.fn(),
}));

// Import AFTER mocks are set up
import { OPFSResourceLoader } from "../opfs-resource-loader";
// @ts-ignore — deep subpath not in package exports map; Vite alias resolves it
import * as extensionLoader from "@earendil-works/pi-coding-agent/dist/core/extensions/loader.js";

// This suite predates pin verification (Task 4 of the Extension Authoring
// Phase 2 plan) and exercises the CJS-eval / factory-shape / error-isolation
// logic in isolation from pinning. OPFSResourceLoader's default `checkPin` is
// a fail-closed deny-all (see opfs-resource-loader.ts), so every test here
// injects an approve-all fake to keep exercising the behaviour it actually
// targets — Task 6 wires the real ledger-backed checkPin at the worker-boot
// call site; approval itself is covered by tests/extension-pin-verify.test.ts.
const approveAllPin = async (): Promise<{ approved: boolean; capabilities: string[] }> => ({
  approved: true,
  capabilities: [],
});

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("OPFSResourceLoader.loadExtensionsAsync()", () => {
  let mockLoadExt: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    resetMemFs();
    mockLoadExt = vi.mocked(extensionLoader.loadExtensionFromFactory);
    mockLoadExt.mockReset();
  });

  it("returns empty when /resources/extensions directory does not exist", async () => {
    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");
    expect(result.extensions).toHaveLength(0);
    expect(result.errors).toHaveLength(0);
    expect(result.runtime).toBeDefined();
    expect(mockLoadExt).not.toHaveBeenCalled();
  });

  it("returns empty when extensions directory exists but has no .js files", async () => {
    memMkdir("/resources/extensions");
    memWriteFile("/resources/extensions/README.md", "# Extensions");
    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");
    expect(result.extensions).toHaveLength(0);
    expect(result.errors).toHaveLength(0);
    expect(mockLoadExt).not.toHaveBeenCalled();
  });

  it("loads a valid extension .js bundle", async () => {
    memWriteFile(
      "/resources/extensions/hello.js",
      "module.exports = function(pi) { pi.registerCommand('/hello', { description: 'greet', handler: async () => {} }); };",
    );
    const fake = fakeExtension("/resources/extensions/hello.js");
    mockLoadExt.mockResolvedValueOnce(fake);

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.extensions).toHaveLength(1);
    expect(result.errors).toHaveLength(0);
    // Verify loadExtensionFromFactory was called with the right path
    expect(mockLoadExt).toHaveBeenCalledWith(
      expect.any(Function),
      "/",
      expect.anything(),
      expect.anything(),
      "/resources/extensions/hello.js",
    );
  });

  it("captures error and continues when extension JS has a syntax error", async () => {
    memWriteFile("/resources/extensions/bad.js", "THIS IS NOT VALID JS {{{{");
    memWriteFile(
      "/resources/extensions/good.js",
      "module.exports = function(pi) {};",
    );
    const fakeGood = fakeExtension("/resources/extensions/good.js");
    // bad.js will fail during new Function() — mockLoadExt is
    // never called for it
    mockLoadExt.mockResolvedValueOnce(fakeGood);

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.errors).toHaveLength(1);
    expect(result.errors[0]!.path).toBe("/resources/extensions/bad.js");
    expect(result.errors[0]!.error).toMatch(/SyntaxError/);
    // good.js still loaded despite the failure
    expect(result.extensions).toHaveLength(1);
  });

  it("captures error and continues when loadExtensionFromFactory throws", async () => {
    memWriteFile("/resources/extensions/broken.js", "module.exports = function(pi) {};");
    mockLoadExt.mockRejectedValueOnce(new Error("Factory init failed"));

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.errors).toHaveLength(1);
    expect(result.errors[0]!.path).toBe("/resources/extensions/broken.js");
    expect(result.errors[0]!.error).toContain("Factory init failed");
    expect(result.extensions).toHaveLength(0);
  });

  it("captures error when extension JS does not export a factory function", async () => {
    memWriteFile("/resources/extensions/no-export.js", "var x = 42;");
    // mockLoadExt not called — error thrown before it

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.errors).toHaveLength(1);
    expect(result.errors[0]!.path).toBe("/resources/extensions/no-export.js");
    expect(result.errors[0]!.error).toMatch(/factory function/);
    expect(result.extensions).toHaveLength(0);
    expect(mockLoadExt).not.toHaveBeenCalled();
  });

  it("loads multiple extensions in parallel, reporting each error independently", async () => {
    memWriteFile("/resources/extensions/alpha.js", "module.exports = function(pi) {};");
    memWriteFile("/resources/extensions/beta.js", "THIS IS BAD JS {{{{");
    memWriteFile("/resources/extensions/gamma.js", "module.exports = function(pi) {};");

    const fakeAlpha = fakeExtension("/resources/extensions/alpha.js");
    const fakeGamma = fakeExtension("/resources/extensions/gamma.js");
    // beta.js fails at new Function(); gamma and alpha succeed
    mockLoadExt
      .mockResolvedValueOnce(fakeAlpha)
      .mockResolvedValueOnce(fakeGamma);

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.extensions).toHaveLength(2);
    expect(result.errors).toHaveLength(1);
    expect(result.errors[0]!.path).toBe("/resources/extensions/beta.js");
  });

  it("caches result so getExtensions() returns the same result after load", async () => {
    memWriteFile("/resources/extensions/ext.js", "module.exports = function(pi) {};");
    const fakeExt = fakeExtension("/resources/extensions/ext.js");
    mockLoadExt.mockResolvedValueOnce(fakeExt);

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);

    // Before load, getExtensions() returns empty
    expect(loader.getExtensions().extensions).toHaveLength(0);

    await loader.loadExtensionsAsync("/");

    // After load, getExtensions() returns the cached result
    const cached = loader.getExtensions();
    expect(cached.extensions).toHaveLength(1);
    expect(cached.extensions[0]).toBe(fakeExt);
  });

  it("accepts exports.default = factory form", async () => {
    memWriteFile(
      "/resources/extensions/esm-style.js",
      "Object.defineProperty(exports, '__esModule', { value: true }); exports.default = function(pi) {};",
    );
    const fakeEsm = fakeExtension("/resources/extensions/esm-style.js");
    mockLoadExt.mockResolvedValueOnce(fakeEsm);

    const loader = new OPFSResourceLoader("/resources", undefined, [], approveAllPin);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.extensions).toHaveLength(1);
    expect(result.errors).toHaveLength(0);
  });
});
