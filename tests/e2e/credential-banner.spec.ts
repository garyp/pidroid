import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("Stronghold persist failure surfaces a dismissible banner", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Fire a synthetic credential_persist_failed event directly through the
  // test seam. This simulates the worker's onPersistError callback firing
  // without needing a real Stronghold write to fail.
  await page.evaluate(() => {
    window.__pidroidTest!.fireCredentialPersistFailed("Stronghold write rejected (test-injected failure)");
  });

  // The banner should appear with the failure message.
  await expect(page.getByRole("alert")).toContainText(/credentials not saved/i, {
    timeout: 5_000,
  });

  // Dismiss the banner.
  await page.getByRole("button", { name: "Dismiss" }).click();

  // The banner should be gone.
  await expect(page.getByRole("alert")).toHaveCount(0);
});
