// tests/extension-pin-verify.test.ts
//
// Task 4 (Extension Authoring Phase 2): OPFSResourceLoader's user-bundle
// branch must verify each `.js` bundle's hash against an injected `checkPin`
// callback BEFORE evaluating it, and refuse (fail closed) any bundle that
// isn't approved — while still loading the other bundles in the same
// directory (per-bundle skip, not a whole-loader abort).
//
// Filesystem harness: modeled on tests/node-fs-split-mounts.test.ts /
// tests/opfs-handle-priming-separation.test.ts. `../src/agent/opfs-fs-root`'s
// real `getCachedSyncHandle` throws synchronously in vitest's Node env (no
// `navigator.storage`), which would mask the pin-verification question behind
// an unrelated "OPFS not available" error before ever reaching
// OpfsDriver's real (un-mocked) deferred-write-buffer + shadow-tree logic
// that lets writeFileSync + readFileSync genuinely round-trip in this
// environment. So each test uses `vi.resetModules()` + `vi.doMock()` +
// dynamic `import()` to load a fresh copy of the dispatcher with
// `opfs-fs-root` mocked to report every path as "not primed"
// (`getCachedSyncHandle` returns `undefined`, `primeSyncHandle` resolves
// without doing anything) and a real `OpfsDriver` registered at `/`.
//
// The pi-coding-agent extension loader (`loadExtensionFromFactory`, a deep
// dist subpath pulling in jiti/Node-only code) is mocked the same way
// `src/agent/__tests__/opfs-resource-loader-extensions.test.ts` mocks it, so
// the approved-bundle case can assert a clean load without depending on
// jiti/createRequire machinery that doesn't run in this harness.
//
// Each test uses its own OPFS root path — the shadow tree + deferred-write
// buffer live on `globalThis` (see fs-drivers/opfs-state.ts) and persist
// across `vi.resetModules()` within a single test file, matching the
// per-test-unique-path convention in tests/opfs-driver.test.ts.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LoadExtensionsResult } from "@earendil-works/pi-coding-agent";

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  vi.restoreAllMocks();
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

/** Minimal valid factory bundle source, matching the shape accepted by the
 *  existing opfs-resource-loader-extensions.test.ts suite. */
const VALID_BUNDLE_SOURCE = "module.exports = function(pi) {};";

/**
 * Load a fresh copy of the OPFS-backed sync dispatcher with `opfs-fs-root`
 * mocked (real deferred-write buffer + shadow tree takes over) and a real
 * `OpfsDriver` registered at the root mount, plus a mocked
 * `loadExtensionFromFactory`. Returns everything a test needs, all bound to
 * the same (fresh) module graph.
 */
async function setup() {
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
    primeSyncHandle: async () => {},
    NOT_AVAILABLE_MSG: "OPFS not available in this environment",
  }));

  vi.doMock("@earendil-works/pi-coding-agent/dist/core/extensions/loader.js", () => ({
    loadExtensionFromFactory: vi.fn(),
  }));

  const nodeFs = await import("../src/stubs/node-fs");
  const snapshotMod = await import("../src/agent/mount/snapshot");
  const registryMod = await import("../src/agent/mount/js-driver-registry");
  const { OpfsDriver } = await import("../src/agent/fs-drivers/opfs");
  const { OPFSResourceLoader } = await import("../src/agent/opfs-resource-loader");
  const { sha256Hex } = await import("../src/agent/extension-hash");
  // @ts-ignore — deep subpath not in package exports map; Vite alias resolves it
  const loaderMod = await import("@earendil-works/pi-coding-agent/dist/core/extensions/loader.js");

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

  const mockLoadExt = vi.mocked(
    (loaderMod as { loadExtensionFromFactory: unknown }).loadExtensionFromFactory as (
      ...args: unknown[]
    ) => unknown,
  );

  return { nodeFs, OPFSResourceLoader, sha256Hex, mockLoadExt };
}

describe("OPFSResourceLoader user-bundle pin verification", () => {
  it("loads the bundle when checkPin approves the matching hash", async () => {
    const { nodeFs, OPFSResourceLoader, sha256Hex, mockLoadExt } = await setup();
    const root = "/pin-verify-approve/resources";
    nodeFs.mkdirSync(`${root}/extensions`, { recursive: true });
    nodeFs.writeFileSync(`${root}/extensions/good.js`, VALID_BUNDLE_SOURCE);

    const expectedHash = await sha256Hex(VALID_BUNDLE_SOURCE);
    const fakeGood = fakeExtension(`${root}/extensions/good.js`);
    mockLoadExt.mockResolvedValueOnce(fakeGood);

    const checkPin = vi.fn().mockResolvedValue({ approved: true, capabilities: [] });
    const loader = new OPFSResourceLoader(root, undefined, [], checkPin);
    const result = await loader.loadExtensionsAsync("/");

    // checkPin was called with the derived extension name and the hash of
    // the exact source string that was read.
    expect(checkPin).toHaveBeenCalledWith("good", expectedHash);

    // Verification passed, so eval was attempted and the bundle loaded.
    expect(result.extensions).toHaveLength(1);
    expect(result.extensions[0]).toBe(fakeGood);
    expect(result.errors).toHaveLength(0);
    expect(mockLoadExt).toHaveBeenCalledTimes(1);
  });

  it("refuses a bundle checkPin denies, while a second approved bundle in the same dir still loads", async () => {
    const { nodeFs, OPFSResourceLoader, mockLoadExt } = await setup();
    const root = "/pin-verify-refuse/resources";
    nodeFs.mkdirSync(`${root}/extensions`, { recursive: true });
    // "evil" has been modified since approval / was never pinned.
    nodeFs.writeFileSync(`${root}/extensions/evil.js`, VALID_BUNDLE_SOURCE);
    // "good" is a distinct, approved bundle in the same directory.
    nodeFs.writeFileSync(
      `${root}/extensions/good.js`,
      "module.exports = function(pi) {}; // approved bundle",
    );

    const fakeGood = fakeExtension(`${root}/extensions/good.js`);
    // Only the approved bundle should ever reach loadExtensionFromFactory —
    // the refused one must throw before the new Function() eval.
    mockLoadExt.mockResolvedValueOnce(fakeGood);

    const checkPin = vi.fn(async (name: string) => ({
      approved: name === "good",
      capabilities: [],
    }));
    const loader = new OPFSResourceLoader(root, undefined, [], checkPin);
    const result = await loader.loadExtensionsAsync("/");

    // The refused bundle is NOT in extensions, and its refusal is recorded
    // in errors with a message that identifies it as a pin failure.
    expect(result.extensions).toHaveLength(1);
    expect(result.extensions[0]).toBe(fakeGood);
    expect(result.errors).toHaveLength(1);
    expect(result.errors[0]!.path).toBe(`${root}/extensions/evil.js`);
    expect(result.errors[0]!.error).toMatch(/not approved|unpinned|modified|refused/i);

    // Per-bundle skip, not a whole-loader abort: the approved bundle still
    // loaded despite the other bundle's refusal.
    expect(mockLoadExt).toHaveBeenCalledTimes(1);
  });

  it("fails closed: a present bundle is refused with the DEFAULT checkPin (no override)", async () => {
    const { nodeFs, OPFSResourceLoader, mockLoadExt } = await setup();
    const root = "/pin-verify-default/resources";
    nodeFs.mkdirSync(`${root}/extensions`, { recursive: true });
    nodeFs.writeFileSync(`${root}/extensions/present.js`, VALID_BUNDLE_SOURCE);

    // No 4th constructor arg at all — must fall back to a deny-all default.
    const loader = new OPFSResourceLoader(root);
    const result = await loader.loadExtensionsAsync("/");

    expect(result.extensions).toHaveLength(0);
    expect(result.errors).toHaveLength(1);
    expect(result.errors[0]!.path).toBe(`${root}/extensions/present.js`);
    expect(result.errors[0]!.error).toMatch(/not approved|unpinned|modified|refused/i);
    expect(mockLoadExt).not.toHaveBeenCalled();
  });
});
