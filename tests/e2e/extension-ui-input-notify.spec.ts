/**
 * Playwright E2E: input sheet, notify toast, and open_url — extension calls
 * ctx.ui.input() / ctx.ui.notify() / ctx.ui.open_url(), verifying the full
 * ExtensionUIHost round-trip via the test-seam helpers.
 *
 * Strategy: use __pidroidTest.fireExtensionUIRequest to synthesise an
 * extension_ui_request event on the running PiRpcClient. The real
 * ExtensionUIHost component renders, user interacts, and the response
 * flows through the real client.send(extension_ui_response) path back
 * to the (mocked) worker.
 */
import { expect, test, waitForWorkerBoot } from "./fixtures/setup";

test("input sheet — submits text", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-input-1", "input", {
      title: "Enter a name",
      placeholder: "Your name",
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Enter a name" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.locator("input").fill("Alice");
  await sheet.getByRole("button", { name: "Submit" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-input-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { text: "Alice" } });
});

test("input sheet — Cancel returns cancelled error", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-input-cancel", "input", {
      title: "Pick a path",
      placeholder: "/home/user",
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Pick a path" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.getByRole("button", { name: "Cancel" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-input-cancel"),
  );
  expect(lastResponse).toEqual({ ok: false, error: "cancelled" });
});

test("notify toast — appears and auto-dismisses", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-notify-1", "notify", {
      message: "File saved successfully",
      level: "success",
      durationMs: 400,
    });
  });

  // Toast should appear.
  const toast = page.locator('[role="status"]').filter({ hasText: "File saved successfully" });
  await expect(toast).toBeVisible({ timeout: 3_000 });

  // Auto-dismiss after 400ms + buffer.
  await expect(toast).not.toBeVisible({ timeout: 2_000 });
});

test("notify toast — manual dismiss with × button", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-notify-2", "notify", {
      message: "Background task running",
      durationMs: 10_000, // long enough it won't auto-dismiss
    });
  });

  const toast = page.locator('[role="status"]').filter({ hasText: "Background task running" });
  await expect(toast).toBeVisible({ timeout: 3_000 });
  await toast.getByRole("button", { name: "Dismiss" }).click();
  await expect(toast).not.toBeVisible({ timeout: 1_000 });
});

test("open_url — resolves ok without UI", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-openurl-1", "open_url", {
      url: "https://example.com",
    });
  });

  // No dialog appears.
  const dialog = page.locator('[role="dialog"]');
  await expect(dialog).not.toBeVisible({ timeout: 1_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-openurl-1"),
  );
  expect((lastResponse as any)?.ok).toBe(true);
});
