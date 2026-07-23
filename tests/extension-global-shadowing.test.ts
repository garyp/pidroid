// tests/extension-global-shadowing.test.ts
//
// Task 5 (Extension Authoring Phase 2): the user-bundle `new Function(...)`
// CJS shim in OPFSResourceLoader must shadow ambient egress/OPFS-ish globals
// (navigator, self, globalThis, fetch, WebSocket, XMLHttpRequest,
// importScripts, indexedDB, caches) so a user bundle sees `undefined` for
// each of them instead of the real host binding. This is a GUARDRAIL, not a
// sandbox: a determined bundle can still reach the real globalThis via
// `Function("return this")()` — see the comment in opfs-resource-loader.ts
// and spec §10.1. Built-in TS factories are never eval'd via `new Function`,
// so this only affects user-installed OPFS `.js` bundles.
//
// Harness: modeled on tests/extension-pin-verify.test.ts. `opfs-fs-root`'s
// real `getCachedSyncHandle` throws synchronously in vitest's Node env (no
// `navigator.storage`), so each test uses `vi.resetModules()` + `vi.doMock()`
// + dynamic `import()` to load a fresh module graph with `opfs-fs-root`
// mocked to report every path as "not primed" and a real `OpfsDriver`
// registered at `/`. `loadExtensionFromFactory` (a deep dist subpath pulling
// in jiti/Node-only code) is mocked the same way.
//
// Proof strategy: rather than reading a value back out of a loaded factory
// (awkward — the loader only exposes a mocked opaque `Extension` object, not
// the bundle's `module.exports`), the bundle itself THROWS if any shadowed
// global is NOT `undefined` inside the eval'd function body. If shadowing is
// applied, none of the checks throw, the bundle's `module.exports = fn`
// executes cleanly, and it loads with zero errors. If shadowing is NOT
// applied (pre-fix), at least one ambient global genuinely resolves in
// vitest's Node env (Node 24 exposes global `navigator`, `fetch`,
// `globalThis`, `WebSocket`), so the corresponding check throws and the
// bundle is recorded as a load error instead.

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

// Every name the loader must shadow. Kept independent from the loader's own
// SHADOWED_GLOBALS constant (not imported) so this test verifies the actual
// observable behavior rather than merely mirroring the implementation list.
const NAMES_TO_CHECK = [
  "navigator",
  "self",
  "globalThis",
  "fetch",
  "WebSocket",
  "XMLHttpRequest",
  "importScripts",
  "indexedDB",
  "caches",
] as const;

/**
 * A bundle that throws during evaluation if any ambient global the loader is
 * supposed to shadow is observably defined. `module`/`exports` are untouched
 * real params (not in the shadow list), so `module.exports = function(){}`
 * still satisfies the loader's "must export a factory function" check when
 * no check throws first.
 */
const SHADOW_CHECK_BUNDLE_SOURCE = `
${NAMES_TO_CHECK.map((name) => `if (typeof ${name} !== "undefined") throw new Error("${name} leaked");`).join("\n")}
module.exports = function(pi) {};
`;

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

  return { nodeFs, OPFSResourceLoader, mockLoadExt };
}

describe("OPFSResourceLoader user-bundle ambient global shadowing", () => {
  it("shadows navigator/self/globalThis/fetch/WebSocket/XMLHttpRequest/importScripts/indexedDB/caches so a user bundle observes them as undefined", async () => {
    const { nodeFs, OPFSResourceLoader, mockLoadExt } = await setup();
    const root = "/global-shadowing/resources";
    nodeFs.mkdirSync(`${root}/extensions`, { recursive: true });
    nodeFs.writeFileSync(`${root}/extensions/probe.js`, SHADOW_CHECK_BUNDLE_SOURCE);

    const fakeProbe = fakeExtension(`${root}/extensions/probe.js`);
    mockLoadExt.mockResolvedValueOnce(fakeProbe);

    const checkPin = vi.fn().mockResolvedValue({ approved: true, capabilities: [] });
    const loader = new OPFSResourceLoader(root, undefined, [], checkPin);
    const result = await loader.loadExtensionsAsync("/");

    // If any shadow check had thrown, this bundle would be in errors instead
    // of extensions — assert BOTH so a silent swallow can't hide a leak.
    expect(result.errors).toEqual([]);
    expect(result.extensions).toHaveLength(1);
    expect(result.extensions[0]).toBe(fakeProbe);
    expect(mockLoadExt).toHaveBeenCalledTimes(1);
  });
});
