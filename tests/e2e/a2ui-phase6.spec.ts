/**
 * E2E: A2UI Phase 6 — slot surfaces and overlay modal.
 *
 * Tests drive the /slot-demo and /overlay-demo extension commands and verify:
 *
 *   SC1 — /slot-demo above → counter surface appears in .slot-panel.slot-above-chat
 *   SC2 — /slot-demo below → counter surface appears in .slot-panel.slot-above-input
 *   SC3 — /slot-demo header → counter surface appears in .slot-panel.slot-header
 *   SC4 — /slot-demo footer → counter surface appears in .slot-panel.slot-footer
 *   SC5 — /slot-demo above then /slot-demo clear → .slot-panel.slot-above-chat disappears
 *   Counter increment — click "+1" button → counter text increments
 *   SC6 show — /overlay-demo → .overlay-backdrop appears with "Are you sure?"
 *   SC6 dismiss — click "Confirm" → .overlay-backdrop disappears
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

type Page = import("@playwright/test").Page;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/**
 * Wait for a slash command to appear in the dropdown (confirming the extension
 * has loaded) then clear the editor.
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
 * Boot the page, wait for worker, confirm /slot-demo command is registered.
 */
async function bootAndWaitForSlotDemo(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await waitForCommand(page, "slot-demo");
}

// ---------------------------------------------------------------------------
// SC1 — /slot-demo above → counter in .slot-panel.slot-above-chat
// ---------------------------------------------------------------------------

test("SC1 (Phase 6): /slot-demo above renders counter surface in slot-above-chat", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  await sendCommand(page, "/slot-demo above");

  const panel = page.locator(".slot-panel.slot-above-chat");
  await expect(panel).toBeVisible({ timeout: 5_000 });
  // The counter surface renders "Above: 0" as the initial label.
  await expect(panel).toContainText("Above", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC2 — /slot-demo below → counter in .slot-panel.slot-above-input
// ---------------------------------------------------------------------------

test("SC2 (Phase 6): /slot-demo below renders counter surface in slot-above-input", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  await sendCommand(page, "/slot-demo below");

  const panel = page.locator(".slot-panel.slot-above-input");
  await expect(panel).toBeVisible({ timeout: 5_000 });
  await expect(panel).toContainText("Below", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC3 — /slot-demo header → counter in .slot-panel.slot-header
// ---------------------------------------------------------------------------

test("SC3 (Phase 6): /slot-demo header renders counter surface in slot-header", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  await sendCommand(page, "/slot-demo header");

  const panel = page.locator(".slot-panel.slot-header");
  await expect(panel).toBeVisible({ timeout: 5_000 });
  await expect(panel).toContainText("Header", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC4 — /slot-demo footer → counter in .slot-panel.slot-footer
// ---------------------------------------------------------------------------

test("SC4 (Phase 6): /slot-demo footer renders counter surface in slot-footer", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  await sendCommand(page, "/slot-demo footer");

  const panel = page.locator(".slot-panel.slot-footer");
  await expect(panel).toBeVisible({ timeout: 5_000 });
  await expect(panel).toContainText("Footer", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC5 — /slot-demo above then /slot-demo clear → slot-above-chat disappears
// ---------------------------------------------------------------------------

test("SC5 (Phase 6): /slot-demo clear removes the above-chat slot surface", async ({ page }) => {
  await bootAndWaitForSlotDemo(page);

  // First place a widget in the above-chat slot.
  await sendCommand(page, "/slot-demo above");
  await expect(page.locator(".slot-panel.slot-above-chat")).toBeVisible({ timeout: 5_000 });

  // Send /slot-demo clear via the test seam's sendPrompt — this bypasses
  // the ChatView's isStreaming check and sends directly to the worker. The
  // Pi RPC client queues the command if the first is still in progress, so
  // this is safe even if agent_end hasn't fired yet.
  await page.evaluate(async () => {
    await window.__pidroidTest!.sendPrompt("/slot-demo clear");
  });

  // The slot panel should disappear once the clear command is processed.
  await expect(page.locator(".slot-panel.slot-above-chat")).not.toBeVisible({ timeout: 10_000 });
});

// ---------------------------------------------------------------------------
// Counter increment — click "+1" → counter label increments
// ---------------------------------------------------------------------------

test("Counter increment (Phase 6): clicking +1 increments the displayed count", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  await sendCommand(page, "/slot-demo above");

  const panel = page.locator(".slot-panel.slot-above-chat");
  await expect(panel).toBeVisible({ timeout: 5_000 });

  // The initial label is "Above: 0".
  await expect(panel).toContainText("Above: 0", { timeout: 5_000 });

  // Click the "+1" button.
  await panel.getByRole("button", { name: "+1" }).click();

  // The label should now show "Above: 1".
  await expect(panel).toContainText("Above: 1", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC6 show — /overlay-demo → .overlay-backdrop with "Are you sure?"
// ---------------------------------------------------------------------------

test("SC6 show (Phase 6): /overlay-demo renders overlay-backdrop with confirm/cancel buttons", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  // Also wait for overlay-demo command to be available.
  await waitForCommand(page, "overlay-demo");

  await sendCommand(page, "/overlay-demo");

  const backdrop = page.locator(".overlay-backdrop");
  await expect(backdrop).toBeVisible({ timeout: 5_000 });
  await expect(backdrop).toContainText("Are you sure?", { timeout: 5_000 });
  await expect(backdrop.getByRole("button", { name: "Confirm" })).toBeVisible({ timeout: 3_000 });
  await expect(backdrop.getByRole("button", { name: "Cancel" })).toBeVisible({ timeout: 3_000 });
});

// ---------------------------------------------------------------------------
// SC6 dismiss — click "Confirm" → .overlay-backdrop disappears
// ---------------------------------------------------------------------------

test("SC6 dismiss (Phase 6): clicking Confirm dismisses the overlay-backdrop", async ({
  page,
}) => {
  await bootAndWaitForSlotDemo(page);
  await waitForCommand(page, "overlay-demo");

  await sendCommand(page, "/overlay-demo");

  const backdrop = page.locator(".overlay-backdrop");
  await expect(backdrop).toBeVisible({ timeout: 5_000 });

  // Click Confirm — the overlay factory calls done("confirmed") which releases the overlay.
  await backdrop.getByRole("button", { name: "Confirm" }).click();

  await expect(backdrop).not.toBeVisible({ timeout: 5_000 });
});
