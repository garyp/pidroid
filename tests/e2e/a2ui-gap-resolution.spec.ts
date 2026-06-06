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

// ---------------------------------------------------------------------------
// MOB1–MOB3 — Sidebar mobile accessibility
// ---------------------------------------------------------------------------

test("MOB1: sidebar toggle button appears on narrow viewport when sidebar has a surface", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 }); // iPhone-sized
  await bootAndSend(page, "/set-sidebar");
  const toggleBtn = page.locator("[data-testid='sidebar-toggle']");
  await expect(toggleBtn).toBeVisible({ timeout: 5_000 });
});

test("MOB2: sidebar drawer opens and renders slot content on narrow viewport", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 });
  await bootAndSend(page, "/set-sidebar");
  await page.locator("[data-testid='sidebar-toggle']").click();
  const drawer = page.locator("[data-testid='sidebar-drawer']");
  await expect(drawer).toBeVisible({ timeout: 3_000 });
  await expect(drawer.locator(".slot-panel")).toBeVisible();
});

test("MOB3: sidebar toggle button is hidden on wide viewport", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await bootAndSend(page, "/set-sidebar");
  const toggleBtn = page.locator("[data-testid='sidebar-toggle']");
  await expect(toggleBtn).not.toBeVisible();
});

// ---------------------------------------------------------------------------
// SD1 — in-chat surface shows read-only after surface.delete()
// ---------------------------------------------------------------------------

test("SD1: in-chat surface shows read-only after surface.delete()", async ({ page }) => {
  test.setTimeout(60_000);
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for checklist command registration via test-seam RPC poll — avoids
  // editor.fill("/") slash-dropdown interaction that can block in CI.
  await page.waitForFunction(
    async () => {
      const cmds = await window.__pidroidTest
        ?.getCommands()
        .catch(() => null);
      return Array.isArray(cmds) && cmds.some((c) => c.name === "/checklist");
    },
    null,
    { timeout: 20_000 },
  );

  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/checklist apples, bananas");
  await page.keyboard.press("Escape"); // dismiss slash dropdown
  await page.keyboard.press("Enter");

  const surface = page.locator(".a2ui-surface-container").first();
  await expect(surface).toBeVisible({ timeout: 5_000 });

  // Before delete: shield must NOT be present.
  await expect(surface.locator(".surface-deleted-shield")).not.toBeVisible();

  // Trigger surface.delete() via the test-seam sendPrompt rather than the
  // editor: the editor is disabled while the checklist agent turn is running,
  // but sendPrompt acks immediately and queues the command for execution once
  // the current turn completes — no need to wait for the editor to re-enable.
  await page.evaluate(async () => {
    await window.__pidroidTest!.sendPrompt("/delete-checklist-surface");
  });

  // After delete: shield must be visible (pointer-events: none overlay).
  // Allow up to 30 s for the checklist turn + delete turn to complete.
  const overlay = surface.locator(".surface-deleted-shield");
  await expect(overlay).toBeVisible({ timeout: 30_000 });

  // The surface content (checklist items) must still be visible.
  await expect(surface.locator("text=apples")).toBeVisible();
  await expect(surface.locator("text=bananas")).toBeVisible();
});
