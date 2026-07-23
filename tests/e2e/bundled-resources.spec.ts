// tests/e2e/bundled-resources.spec.ts
//
// Verify that:
//   1. fs_read_bytes dispatches /assets/pi-coding-agent/README.md through the
//      BundledResourcesDriver (read-only mount) and returns non-empty content.
//   2. fs_write_bytes returns "mount is read-only" for /assets/pi-coding-agent/* paths.
//
// These tests call Tauri commands directly via the test seam (invokeRead /
// invokeWrite) so they do NOT need the agent worker to be booted. This keeps
// the suite fast and keeps the tests focused on mount-registry dispatch rather
// than agent logic.
//
// In E2E the Tauri IPC layer is the mock from tests/e2e/fixtures/tauri-mock.ts,
// which mirrors the real Rust BundledResourcesDriver behaviour for
// /assets/pi-coding-agent/* paths. The Rust driver itself is covered by cargo
// unit tests in src-tauri/src/mount/drivers/bundled_resources.rs.

import { test, expect } from "./fixtures/setup";

test("read tool fetches /assets/pi-coding-agent/README.md", async ({ page }) => {
  await page.goto("/");
  // invokeRead is available as soon as window.__pidroidTest is set, which
  // happens synchronously during module evaluation (before the worker boots).
  await page.waitForFunction(
    () => typeof window.__pidroidTest?.invokeRead === "function",
    null,
    { timeout: 15_000 },
  );

  const content = await page.evaluate(async () => {
    return window.__pidroidTest!.invokeRead("/assets/pi-coding-agent/README.md");
  });

  expect(content).toBeTruthy();
  expect(content.length).toBeGreaterThan(100);
});

test("write to /assets/pi-coding-agent/* is rejected with read-only error", async ({ page }) => {
  await page.goto("/");
  await page.waitForFunction(
    () => typeof window.__pidroidTest?.invokeWrite === "function",
    null,
    { timeout: 15_000 },
  );

  const err = await page.evaluate(async () => {
    try {
      await window.__pidroidTest!.invokeWrite("/assets/pi-coding-agent/foo.md", "x");
      return null;
    } catch (e) {
      return e instanceof Error ? e.message : String(e);
    }
  });

  // The bundled-docs mount is layer2_write:false, so the Rust boundary rejects
  // the write by per-mount policy (ensure_layer2_write in fs_bridge.rs) before
  // the read-only driver is reached. The mock mirrors that message.
  expect(err).toMatch(/not writable|read-only|ReadOnly/);
});
