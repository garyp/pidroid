// tests/helpers/mount-test-setup.ts
//
// Test seam for the Plan B layer-1 sync dispatcher (`src/stubs/node-fs.ts`).
//
// The dispatcher consults a mount snapshot + JsDriverRegistry to route each
// sync call to the registered OpfsDriver.  Both are populated at worker
// boot in production.  Unit tests need an equivalent setup:
//
//   * `installLegacyRootMount()` — installs a snapshot with a single
//     `/` mount served by `js:opfs` and registers an `OpfsDriver("/")`.
//     This mirrors the pre-Plan-B behavior where every path was OPFS-served,
//     so existing tests using arbitrary paths like `/test-shadow/foo` keep
//     working.
//
//   * `installSnapshot(snapshot, drivers)` — explicit snapshot + driver
//     registration for tests that need a richer mount table.
//
//   * `resetMountTestState()` — clears the snapshot and registry so tests
//     observe a clean slate.  Call in afterEach.
//
// All three helpers are gated by being imported only from tests; production
// code uses `loadMountSnapshot()` + `setJsDriverRegistry()` at worker boot.

import {
  JsDriverRegistry,
  setJsDriverRegistry,
} from "../../src/agent/mount/js-driver-registry";
import { setMountSnapshotForTests } from "../../src/agent/mount/snapshot";
import { OpfsDriver } from "../../src/agent/fs-drivers/opfs";
import type { MountSnapshot } from "../../src/agent/mount/types";

/** Minimal single-mount snapshot: `/` → js:opfs read/write. */
export const LEGACY_ROOT_SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    {
      prefix: "/",
      driver_kind: "js",
      js_driver_id: "opfs",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
    },
  ],
  child_mounts: {},
};

/**
 * Snapshot used by Plan B production worker boot.  Two layer-1-relevant
 * entries: the OPFS mount at /home/user/.pi and the root sandbox (which is
 * NOT layer-1-allowed — layer-1 policy denies it).
 */
export const PLAN_B_SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    {
      prefix: "/home/user/.pi",
      driver_kind: "js",
      js_driver_id: "opfs",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
    },
    {
      prefix: "/assets/pi-coding-agent",
      driver_kind: "bundled_resources",
      capabilities: { readable: true, writable: false },
      policy: { layer2_read: true, layer2_write: false, requires_write_approval: false },
    },
    {
      prefix: "/",
      driver_kind: "sandbox",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
    },
  ],
  child_mounts: {
    "/": [["home", "js"], ["assets", "bundled_resources"]],
    "/home": [["user", "js"]],
    "/home/user": [[".pi", "js"]],
    "/assets": [["pi-coding-agent", "bundled_resources"]],
  },
};

/**
 * Install a snapshot where `/` is served by a single OpfsDriver.  Mirrors the
 * pre-Plan-B layer-1 behavior so tests that use arbitrary paths
 * (`/test-shadow/foo`, `/buf-test/...`) keep working without per-path setup.
 */
export function installLegacyRootMount(): void {
  setMountSnapshotForTests(LEGACY_ROOT_SNAPSHOT);
  const registry = new JsDriverRegistry();
  registry.registerSync("opfs", new OpfsDriver("/"));
  registry.freeze();
  setJsDriverRegistry(registry);
}

/**
 * Install a custom snapshot + driver registry for tests that need richer
 * mount topology (e.g. a /home/user/.pi mount distinct from /).
 */
export function installSnapshot(
  snapshot: MountSnapshot,
  drivers: JsDriverRegistry,
): void {
  setMountSnapshotForTests(snapshot);
  setJsDriverRegistry(drivers);
}

/**
 * Clear snapshot + registry between tests.  Call in afterEach when a test
 * file mixes mount configurations.
 */
export function resetMountTestState(): void {
  setMountSnapshotForTests(null);
  setJsDriverRegistry(null);
}
