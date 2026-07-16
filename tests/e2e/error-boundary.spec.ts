/**
 * Journey: Error boundary
 *
 * Verifies that a render crash inside the tab content area shows a useful
 * error fallback instead of blanking the entire screen. The tab bar (chat
 * chrome) must remain visible so the user can navigate away.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("error boundary", () => {
  test("shows an error fallback instead of a blank screen when a renderer crashes", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Trigger a controlled render crash via the test seam. This registers a
    // renderer that throws and fires a custom_entry_appended event that
    // causes React to render (and crash on) that entry.
    await page.evaluate(() => window.__pidroidTest!.triggerRenderCrash());

    // The content area should show an error fallback, not a blank page.
    await expect(page.locator(".error-boundary-fallback")).toBeVisible({ timeout: 5_000 });

    // The tab bar (chat chrome) must still be visible — the crash should be
    // scoped to the content area, not the whole app.
    await expect(page.locator(".tab-bar")).toBeVisible();
  });

  test("clicking Try again recovers without needing to switch tabs", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.evaluate(() => window.__pidroidTest!.triggerRenderCrash());
    await expect(page.locator(".error-boundary-fallback")).toBeVisible({ timeout: 5_000 });

    await page.getByRole("button", { name: "Try again" }).click();

    // Recovery must not depend on navigating away from the Chat tab: the
    // fallback should clear and the normal chat UI should come back.
    await expect(page.locator(".error-boundary-fallback")).not.toBeVisible();
    await expect(page.getByPlaceholder(/Type a message/)).toBeVisible();
  });
});
