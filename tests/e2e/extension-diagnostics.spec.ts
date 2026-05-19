import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// Verifies that extension_error events surface in DiagnosticsView.
// Rather than writing a malformed extension bundle to OPFS (which would
// require worker-level file priming), we use the test seam to fire a
// synthetic extension_error event directly on the PiRpcClient — the same
// path the real worker uses when loader errors are emitted post-boot.

test("extension loader errors appear in DiagnosticsView", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Navigate to Diagnostics tab.
  await page.getByRole("button", { name: "Diagnostics" }).click();

  // No extension errors yet — section should be absent.
  await expect(page.locator(".extension-error-item")).toHaveCount(0);

  // Fire a synthetic extension_error via the test seam.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionError(
      "/resources/extensions/bad-ext.js",
      "SyntaxError: Unexpected token '<'",
    );
  });

  // The error row should appear in the diagnostics view.
  const errorItem = page.locator(".extension-error-item").first();
  await expect(errorItem).toBeVisible({ timeout: 3_000 });
  await expect(errorItem).toContainText("bad-ext.js");

  // Click to expand and reveal the message.
  await errorItem.click();
  await expect(errorItem).toContainText("SyntaxError");
});

test("DiagnosticsView renders without errors on clean boot", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.getByRole("button", { name: "Diagnostics" }).click();

  // No extension errors on a clean boot (OPFS is empty, no extensions installed).
  await expect(page.locator(".extension-error-item")).toHaveCount(0);

  // WebView capabilities section should be present.
  await expect(page.getByText("WebView Capabilities")).toBeVisible({ timeout: 5_000 });
});
