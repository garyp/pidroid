/**
 * Playwright E2E: select bottom sheet — extension calls ctx.ui.select(),
 * user taps an option or Cancel, response flows back to the extension.
 *
 * Strategy: use __pidroidTest.fireExtensionUIRequest to synthesise an
 * extension_ui_request event on the running PiRpcClient. The real
 * ExtensionUIHost component renders, user interacts, and the response
 * flows through the real client.send(extension_ui_response) path back
 * to the (mocked) worker.
 */
import { expect, test, waitForWorkerBoot } from "./fixtures/setup";

test("select sheet — picks option by index", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-select-1", "select", {
      title: "Pick a fruit",
      options: ["Apple", "Banana", "Cherry"],
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Pick a fruit" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await expect(sheet).toContainText("Apple");
  await expect(sheet).toContainText("Banana");
  await expect(sheet).toContainText("Cherry");

  await sheet.getByRole("option", { name: "Banana" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-select-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { index: 1, label: "Banana" } });
});

test("select sheet — Cancel returns dismissed error", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-select-2", "select", {
      options: ["X", "Y"],
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "X" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.getByRole("button", { name: "Cancel" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-select-2"),
  );
  expect(lastResponse).toEqual({ ok: false, error: "dismissed" });
});
