/**
 * E2E coverage for the Settings → Local model "Speculative decoding (MTP)"
 * control (`LocalModelSection`, driving LiteRT-LM's
 * `ExperimentalFlags.enableSpeculativeDecoding`).
 *
 * Mirrors tests/e2e/local-llm-constrained-decoding.spec.ts exactly — same
 * catalog-independent reasoning (this control renders from
 * LocalModelSection's own state, not a catalog row) and the same "re-apply
 * path" bug shape from docs/dev/test-infrastructure.md: the worker's copy is
 * module state with no SettingsManager counterpart, so a worker restart
 * resets it to "auto" until App.tsx re-pushes the persisted value at boot.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

const CONTROL = "[data-testid='local-model-speculative-decoding']";

async function openSettings(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
}

test.describe("Settings → Local model: speculative decoding (MTP)", () => {
  test("defaults to auto, and a chosen mode survives a full page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    const control = page.locator(CONTROL);
    await expect(control).toBeVisible({ timeout: 10_000 });
    await expect(control).toHaveValue("auto");

    await control.selectOption("on");
    await expect(control).toHaveValue("on");

    await page.reload();
    await waitForWorkerBoot(page);
    await openSettings(page);

    await expect(page.locator(CONTROL)).toHaveValue("on", { timeout: 10_000 });
  });

  test("offers exactly the three documented modes", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    const options = await page.locator(`${CONTROL} option`).allTextContents();
    expect(options).toEqual([
      "Auto (use the model's default)",
      "Always on",
      "Always off",
    ]);
  });
});
