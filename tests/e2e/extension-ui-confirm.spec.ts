/**
 * Playwright E2E: confirm dialog — extension calls ctx.ui.confirm(), user
 * taps OK or Cancel, response flows back to the extension.
 *
 * Strategy: use __pidroidTest.fireExtensionUIRequest to synthesise an
 * extension_ui_request event on the running PiRpcClient. The real
 * ExtensionUIHost component renders, user interacts, and the response
 * flows through the real client.send(extension_ui_response) path back
 * to the (mocked) worker.
 */
import { expect, test, waitForWorkerBoot } from "./fixtures/setup";

test("confirm dialog — OK resolves confirmed: true", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Inject a synthetic extension_ui_request for "confirm".
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-confirm-1", "confirm", {
      title: "Confirm action",
      message: "Are you sure you want to proceed?",
    });
  });

  // Dialog should appear.
  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await expect(dialog).toContainText("Are you sure you want to proceed?");
  await expect(dialog).toContainText("Confirm action");

  // Click OK.
  await dialog.getByRole("button", { name: "OK" }).click();

  // Dialog should disappear.
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  // The response sent to the worker should contain confirmed: true.
  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-confirm-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { confirmed: true } });
});

test("confirm dialog — Cancel resolves confirmed: false", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-confirm-2", "confirm", {
      message: "Proceed?",
      cancelLabel: "No",
      confirmLabel: "Yes",
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await dialog.getByRole("button", { name: "No" }).click();
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-confirm-2"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { confirmed: false } });
});

test("confirm dialog — timeout auto-resolves confirmed: false", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-confirm-3", "confirm", {
      message: "Quick question",
      timeoutMs: 300,
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  // Wait for auto-dismiss (300ms + buffer).
  await expect(dialog).not.toBeVisible({ timeout: 2_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-confirm-3"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { confirmed: false } });
});
