/**
 * E2E: A2UI gap-resolution — Task 6: OverlayOptions width/maxHeight.
 *
 * Tests verify that extension-supplied OverlayOptions are respected when
 * rendering overlay panels:
 *
 *   OV1 — /overlay-wide → .overlay-panel rendered at ~600px (custom width)
 *   OV2 — /overlay-default → .overlay-panel rendered at ≤480px (default width)
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

type Page = import("@playwright/test").Page;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/**
 * Wait for a slash command to appear in the dropdown then clear the editor.
 */
async function waitForCommand(page: Page, commandName: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page
      .locator(".slash-dropdown-name")
      .filter({ hasText: new RegExp(`^/${commandName}$`) }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");
}

/**
 * Submit a slash command via the composer. Presses Escape first to dismiss
 * any open slash dropdown, then Enter to send.
 */
async function sendCommand(page: Page, command: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill(command);
  await page.keyboard.press("Escape"); // dismiss slash dropdown
  await page.keyboard.press("Enter");
}

/**
 * Boot the page and wait until the named overlay command is registered.
 */
async function bootAndSend(page: Page, command: string): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  // Wait for slot-demo so we know the sample extension loaded.
  await waitForCommand(page, "slot-demo");
  const commandName = command.replace(/^\//, "").split(" ")[0]!;
  await waitForCommand(page, commandName);
  await sendCommand(page, command);
}

// ---------------------------------------------------------------------------
// OV1 — /overlay-wide → .overlay-panel rendered at ~600px
// ---------------------------------------------------------------------------

test("OV1: overlay respects custom width from OverlayOptions", async ({ page }) => {
  await bootAndSend(page, "/overlay-wide");
  const panel = page.locator(".overlay-panel");
  await expect(panel).toBeVisible({ timeout: 5_000 });
  const box = await panel.boundingBox();
  // Allow ±20px tolerance around the 600px target.
  expect(box?.width).toBeGreaterThanOrEqual(580);
  expect(box?.width).toBeLessThanOrEqual(620);
});

// ---------------------------------------------------------------------------
// OV2 — /overlay-default → .overlay-panel rendered at ≤480px
// ---------------------------------------------------------------------------

test("OV2: overlay uses default dimensions when OverlayOptions is omitted", async ({ page }) => {
  await bootAndSend(page, "/overlay-default");
  const panel = page.locator(".overlay-panel");
  await expect(panel).toBeVisible({ timeout: 5_000 });
  const box = await panel.boundingBox();
  // Default maxWidth is 480px — panel must fit within that.
  expect(box?.width).toBeLessThanOrEqual(490);
});
