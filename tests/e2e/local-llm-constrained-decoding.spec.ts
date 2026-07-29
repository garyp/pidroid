/**
 * E2E coverage for the Settings → Local model "Constrained decoding" control
 * (`LocalModelSection`, driving LiteRT-LM's
 * `ExperimentalFlags.enableConversationConstrainedDecoding`).
 *
 * Runs on the DEFAULT chromium project, not `chromium-local-model`: this
 * control is catalog-independent — it renders from `LocalModelSection`'s own
 * state, not from a catalog row — so it does not need the `PIDROID_E2E=1`
 * override server that `local-model-settings.spec.ts` requires. Keeping it off
 * that project also keeps the filename clear of the `local-model-*`
 * testMatch/testIgnore patterns in playwright.config.ts.
 *
 * The reload leg is the point of this spec. The worker's copy of the mode is
 * module state with no SettingsManager counterpart, so a worker restart resets
 * it to "auto"; `App.tsx` re-pushes the persisted value at boot to compensate
 * (see `src/lib/local-llm-settings.ts`). That is the "re-apply path" bug shape
 * from docs/dev/test-infrastructure.md, and a reload is the only place it is
 * observable end-to-end — `waitForWorkerBoot` passing after the reload proves
 * the boot push did not throw, and the restored value proves it had something
 * to push.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

const CONTROL = "[data-testid='local-model-constrained-decoding']";

async function openSettings(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
}

test.describe("Settings → Local model: constrained decoding", () => {
  test("defaults to auto, and a chosen mode survives a full page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    // "auto" is the pre-existing Kotlin-side heuristic (on iff the request
    // declares tools), so the default must not change behaviour for anyone
    // who never touches this control.
    const control = page.locator(CONTROL);
    await expect(control).toBeVisible({ timeout: 10_000 });
    await expect(control).toHaveValue("auto");

    await control.selectOption("off");
    await expect(control).toHaveValue("off");

    // Reload: new page, new worker, worker-side mode back to its "auto"
    // default until App.tsx re-pushes.
    await page.reload();
    await waitForWorkerBoot(page);
    await openSettings(page);

    await expect(page.locator(CONTROL)).toHaveValue("off", { timeout: 10_000 });
  });

  test("offers exactly the three documented modes", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    const values = await page.locator(`${CONTROL} option`).evaluateAll((opts) =>
      opts.map((o) => (o as HTMLOptionElement).value),
    );
    // Mirrors LocalLlmRequest.constrainedDecoding's wire union; the Kotlin host
    // falls back to the heuristic for anything it does not recognize, so a
    // fourth option here would silently behave as "auto".
    expect(values).toEqual(["auto", "on", "off"]);
  });
});
