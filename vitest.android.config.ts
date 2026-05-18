// Separate vitest config for Android emulator tests. Excluded from the
// default `npm test` run because it depends on a connected emulator and
// an installed APK — the regular unit-test suite needs to stay portable.
//
// Run with `npm run test:android` (which also builds + installs the APK).

import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["tests/android/**/*.spec.ts"],
    globalSetup: ["tests/android/global-setup.ts"],
    // Each spec drives the app's lifecycle (force-stop + clear data); they
    // must not race for the same emulator.
    fileParallelism: false,
    // Cold WebView start + Cargo cache miss → boot can take a while.
    // The persistence specs restart the activity multiple times within a
    // single test, so the per-test timeout needs headroom for two boots.
    testTimeout: 180_000,
    hookTimeout: 90_000,
    // Hide vitest's environment chatter — these tests aren't browser tests.
    environment: "node",
  },
});
