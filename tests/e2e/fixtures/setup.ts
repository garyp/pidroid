// Shared Playwright fixtures. Tests import { test, expect } from this file
// instead of @playwright/test directly so the tauri-mock is injected before
// any page script runs, and each test gets a fresh OPFS state.

import { test as base, expect } from "@playwright/test";
import { tauriMockInitScript } from "./tauri-mock";

export const test = base.extend({
  page: async ({ page }, use) => {
    await page.addInitScript(tauriMockInitScript);
    // Forward browser console to test output so worker errors are visible.
    page.on("console", (msg) => {
      const t = msg.text();
      // Only forward errors, warnings, or debug-rpc traces (skip Vite chatter).
      const keep =
        msg.type() === "error" ||
        msg.type() === "warning" ||
        t.startsWith("[pidroid");
      if (keep) console.log(`[page ${msg.type()}]`, t);
    });
    page.on("pageerror", (err) => {
      console.log("[pageerror]", err.message);
    });

    // Clear all OPFS state before every test so sessions, settings, and
    // credentials written by one test cannot bleed into the next.
    //
    // Strategy: navigate to the app just long enough for window.__pidroidTest
    // to be available (it's set synchronously during module evaluation, before
    // the agent worker boots), call clearOPFS(), then navigate away so the
    // test's own page.goto("/") starts from a fully clean OPFS.
    //
    // The agent worker only writes OPFS when a session is created (after a
    // sendPrompt), so clearing at this point — before the worker finishes
    // booting — is race-free in practice.
    await page.goto("/");
    // Wait for window.__pidroidTest to be set (set during main.tsx module
    // evaluation, before React renders and before the worker starts).
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });
    await page.evaluate(async () => {
      // Fail fast: surface any OPFS clearing error as a test failure rather
      // than silently continuing with stale state.
      await window.__pidroidTest!.clearOPFS();
    });
    // Navigate away so the test's own page.goto("/") gets a clean boot with
    // empty OPFS.
    await page.goto("about:blank");

    await use(page);
  },
});

export { expect };

/** Wait until the agent worker has logged its Phase 4a boot marker. */
export async function waitForWorkerBoot(page: import("@playwright/test").Page): Promise<void> {
  await page.waitForFunction(
    () => {
      const root = document.getElementById("root");
      return !!root && !root.textContent?.includes("Booting agent");
    },
    null,
    { timeout: 15_000 },
  );
}
