// tests/setup-default-mount.ts
//
// vitest setupFile — installs the legacy single-mount snapshot + OpfsDriver
// so the layer-1 dispatcher in `src/stubs/node-fs.ts` resolves arbitrary
// paths (e.g. `/test-shadow/foo`) the same way the pre-Plan-B node-fs.ts
// did.  Without this, every test that calls `mkdirSync("/x")` would error
// because no snapshot is loaded.
//
// Tests that need a custom mount topology (e.g. a real `/home/user/.pi`
// mount distinct from `/`) should import `installSnapshot` /
// `resetMountTestState` from `tests/helpers/mount-test-setup.ts` and
// override per-test in beforeEach.

import { beforeEach } from "vitest";
import { installLegacyRootMount } from "./helpers/mount-test-setup";

beforeEach(() => {
  installLegacyRootMount();
});
