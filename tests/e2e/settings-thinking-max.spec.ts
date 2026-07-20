import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("settings thinking level", () => {
  test("thinking level dropdown offers max", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for the catalog to load (provider dropdown appears after sendListModels resolves)
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 5_000 });

    const options = await page
      .locator('select[data-testid="thinking-level"] option')
      .allInnerTexts();
    expect(options).toContain("max");
  });
});
