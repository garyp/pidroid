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
    await use(page);
  },
});

export { expect };

/** Click a tab in the header by visible label. */
export async function clickTab(page: import("@playwright/test").Page, label: "Chat" | "Sessions" | "Settings" | "Diagnostics"): Promise<void> {
  await page.getByRole("button", { name: label, exact: true }).first().click();
  await page.waitForFunction(
    (l) => document.querySelector("button.tab.active")?.textContent?.trim() === l,
    label,
    { timeout: 5_000 },
  );
}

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
