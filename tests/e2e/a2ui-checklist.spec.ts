/**
 * E2E: A2UI surface-based checklist rendering and toggle round-trip.
 *
 * This test verifies the live surface-ops channel end-to-end:
 *   1. The /checklist command triggers the sample-checklist extension.
 *   2. The extension emits surface_op events that SurfaceStore buffers.
 *   3. A2uiSurfaceContainer folds the ops through MessageProcessor and renders
 *      via A2uiSurface (pidroidCatalog primitives: Text, Row, Column, Button).
 *   4. Tapping a row fires a surface_action Pi RPC command back to the worker,
 *      which re-emits updateDataModel → A2UI re-renders the toggled row.
 *
 * DOM shape (A2UI v0.9 basicCatalog, no markdown renderer configured):
 *   <button>                 ← Button component
 *     <div style="flex-direction: row">  ← Row
 *       <div>[ ]</div>       ← Text(mark)  — "[ ]" or "[x]"
 *       <div>milk</div>      ← Text(label)
 *     </div>
 *   </button>
 *
 * We scope assertions to button elements containing the label text to avoid
 * strict-mode violations when the same text also appears in the chat message.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("checklist surface renders rows and toggles via the live channel", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for /checklist command to appear in the slash dropdown so we know
  // the sample-checklist extension has loaded.
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "checklist" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // Submit the /checklist command.
  await editor.fill("/checklist milk, eggs, bread");
  // Dismiss the slash dropdown before submitting.
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");

  // The generic A2UI surface renders three rows as Button components.
  // Scope to buttons to avoid strict-mode violations with the chat message text.
  const milkRow = page.locator("button").filter({ hasText: "milk" });
  const eggsRow = page.locator("button").filter({ hasText: "eggs" });
  const breadRow = page.locator("button").filter({ hasText: "bread" });

  await expect(milkRow).toBeVisible({ timeout: 10_000 });
  await expect(eggsRow).toBeVisible();
  await expect(breadRow).toBeVisible();

  // All items start undone.
  await expect(milkRow).toContainText("[ ]");
  await expect(eggsRow).toContainText("[ ]");
  await expect(breadRow).toContainText("[ ]");

  // Tap to toggle milk: surface_action → worker re-emits updateDataModel →
  // SurfaceStore notifies → A2uiSurfaceContainer re-renders with "[x]".
  await milkRow.click();
  await expect(milkRow).toContainText("[x]", { timeout: 5_000 });
  await expect(eggsRow).toContainText("[ ]"); // others unaffected
  await expect(breadRow).toContainText("[ ]");
});
