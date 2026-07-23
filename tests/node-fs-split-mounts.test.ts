// tests/node-fs-split-mounts.test.ts
//
// Regression guard for the Phase-1 mount-split bug in `src/stubs/node-fs.ts`:
// pi-coding-agent's own trusted I/O (SessionManager writing JSONL session
// files, worker boot writing models.json / approvals.json) must resolve at
// layer 1 for every OPFS sub-mount (js:opfs-resources, js:opfs-settings,
// js:opfs-models, js:opfs-sessions, js:opfs-ledger, plus the original js:opfs).
//
// Layer-1 access is now keyed on each mount's per-mount `layer1_read`/
// `layer1_write` policy (true for the JS/OPFS mounts, absent → denied for the
// Rust-backed sandbox/bundled mounts), replacing the old driver-kind allowlist.
//
// This is exactly the worker-boot/persistence-cycle bug shape AGENTS.md
// calls out as needing a matching unit test — it was previously covered
// only by an E2E test, with no fast regression guard.  This file proves
// layer-1 dispatch resolves (does not throw the "not accessible from sync
// layer 1" error) for a representative path under each sub-mount, using
// `SPLIT_SNAPSHOT` (tests/helpers/mount-test-setup.ts), which mirrors the
// real Rust registry (`src-tauri/src/lib.rs`'s `register_js_with_policy`
// calls).
//
// `getCachedSyncHandle` (real, un-mocked) throws synchronously in Node env
// (no `navigator.storage`), which would mask the layer-1 policy question
// behind an unrelated "OPFS not available" error before ever reaching the
// deferred-write-buffer / shadow-tree logic that lets writeFileSync +
// readFileSync actually round-trip in this environment. So — like the
// "deferred write buffer" tests in tests/node-fs-opfs.test.ts — this file
// uses `vi.resetModules()` + `vi.doMock()` + dynamic `import()` to load a
// fresh copy of the dispatcher with `../src/agent/opfs-fs-root` mocked to
// report every path as "unprimed" (`getCachedSyncHandle` returns
// `undefined`), which routes writes through `OpfsDriver`'s real (un-mocked)
// deferred-write buffer and shadow tree, giving a genuine round trip.
//
// A plain top-of-file `vi.mock(...)` does NOT work here: `tests/setup-
// default-mount.ts` (a global vitest setupFile) imports the real
// `opfs-fs-root` module (via `mount-test-setup.ts` -> `OpfsDriver`) before
// this test file's hoisted mock is registered, so the real module is
// already cached. `vi.resetModules()` clears that cache so the subsequent
// `vi.doMock()` + dynamic `import()` actually takes effect.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SPLIT_SNAPSHOT } from "./helpers/mount-test-setup";

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  vi.restoreAllMocks();
});

/**
 * Load a fresh copy of node-fs.ts with `../src/agent/opfs-fs-root` mocked so
 * every path reports as "not primed" (real deferred-write-buffer + shadow
 * tree logic in OpfsDriver takes over), and install `SPLIT_SNAPSHOT` with a
 * real sync `OpfsDriver` registered per js:opfs* sub-mount id — mirroring
 * `worker.ts` registering one `OpfsDriver` per JS mount entry.
 */
async function loadWithSplitMounts() {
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

  const nodeFs = await import("../src/stubs/node-fs");
  const snapshotMod = await import("../src/agent/mount/snapshot");
  const registryMod = await import("../src/agent/mount/js-driver-registry");
  const { OpfsDriver } = await import("../src/agent/fs-drivers/opfs");

  snapshotMod.setMountSnapshotForTests(SPLIT_SNAPSHOT);
  const registry = new registryMod.JsDriverRegistry();
  registry.registerSync("opfs", new OpfsDriver("/home/user/.pi"));
  registry.registerSync("opfs-resources", new OpfsDriver("/home/user/.pi/resources"));
  registry.registerSync("opfs-settings", new OpfsDriver("/home/user/.pi/settings"));
  registry.registerSync("opfs-models", new OpfsDriver("/home/user/.pi/models.json"));
  registry.registerSync("opfs-sessions", new OpfsDriver("/home/user/.pi/agent/sessions"));
  registry.registerSync("opfs-ledger", new OpfsDriver("/home/user/.pi/extensions"));
  registry.freeze();
  registryMod.setJsDriverRegistry(registry);

  return nodeFs;
}

describe("layer-1 dispatch across the Phase-1 mount split", () => {
  it("writes and round-trips a session file under opfs-sessions", async () => {
    const nodeFs = await loadWithSplitMounts();
    const path = "/home/user/.pi/agent/sessions/regression-x.jsonl";
    expect(() => nodeFs.writeFileSync(path, '{"type":"turn"}\n')).not.toThrow();
    expect(nodeFs.readFileSync(path, "utf-8")).toBe('{"type":"turn"}\n');
  });

  it("writes and existsSync resolves for models.json under opfs-models", async () => {
    const nodeFs = await loadWithSplitMounts();
    const path = "/home/user/.pi/models.json";
    expect(() => nodeFs.writeFileSync(path, "{}")).not.toThrow();
    expect(nodeFs.existsSync(path)).toBe(true);
  });

  it("writes and round-trips a file under opfs-resources", async () => {
    const nodeFs = await loadWithSplitMounts();
    const path = "/home/user/.pi/resources/some-extension/config.json";
    expect(() => nodeFs.writeFileSync(path, "{}")).not.toThrow();
    expect(nodeFs.readFileSync(path, "utf-8")).toBe("{}");
  });

  it("writes and round-trips a file under opfs-settings", async () => {
    const nodeFs = await loadWithSplitMounts();
    const path = "/home/user/.pi/settings/user.json";
    expect(() => nodeFs.writeFileSync(path, "{}")).not.toThrow();
    expect(nodeFs.readFileSync(path, "utf-8")).toBe("{}");
  });

  it("writes and round-trips a file under opfs-ledger (extensions)", async () => {
    const nodeFs = await loadWithSplitMounts();
    const path = "/home/user/.pi/extensions/ledger.json";
    expect(() => nodeFs.writeFileSync(path, "[]")).not.toThrow();
    expect(nodeFs.readFileSync(path, "utf-8")).toBe("[]");
  });

  it("still round-trips a file under the original opfs root mount", async () => {
    const nodeFs = await loadWithSplitMounts();
    const path = "/home/user/.pi/approvals.json";
    expect(() => nodeFs.writeFileSync(path, "{}")).not.toThrow();
    expect(nodeFs.readFileSync(path, "utf-8")).toBe("{}");
  });

  it("none of the sub-mount writes throw the layer-1 policy-denial error", async () => {
    const nodeFs = await loadWithSplitMounts();
    const paths = [
      "/home/user/.pi/agent/sessions/y.jsonl",
      "/home/user/.pi/models.json",
      "/home/user/.pi/resources/y/config.json",
      "/home/user/.pi/settings/y.json",
      "/home/user/.pi/extensions/y.json",
    ];
    for (const path of paths) {
      let caught: unknown;
      try {
        nodeFs.writeFileSync(path, "y");
      } catch (e) {
        caught = e;
      }
      expect(caught).toBeUndefined();
    }
  });

  it("denies layer-1 access to the Rust-backed mounts by per-mount policy", async () => {
    // The sandbox (/) and bundled_resources (/assets/...) mounts omit layer1_*
    // in the snapshot → node-fs reads them as layer-1-denied. This is the
    // per-mount-policy replacement for the old driver-kind allowlist.
    const nodeFs = await loadWithSplitMounts();
    expect(() => nodeFs.readFileSync("/etc/passwd")).toThrow(/layer1_read denied by policy/);
    expect(() => nodeFs.readFileSync("/assets/pi-coding-agent/README.md")).toThrow(
      /layer1_read denied by policy/,
    );
    expect(() => nodeFs.writeFileSync("/some/sandbox/file", "x")).toThrow(
      /layer1_write denied by policy/,
    );
  });
});
