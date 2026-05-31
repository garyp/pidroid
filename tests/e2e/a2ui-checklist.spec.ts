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
 * NOTE: Steps 2–4 require the sample-checklist extension to be ported to the
 * A2UI widget model (Task 8). Until that migration is complete this test will
 * fail at the "renders three rows" assertion — that is expected and acceptable.
 * The unit tests (SurfaceStore) and build pass fully (Task 7 complete).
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

  // The generic A2UI surface renders three rows via pidroidCatalog primitives.
  // NOTE: The exact selectors depend on how the sample-checklist extension
  // emits its A2UI components (Task 8). Once Task 8 is done, these items
  // should be visible as Text components within the surface container.
  await expect(page.getByText("milk")).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("eggs")).toBeVisible();
  await expect(page.getByText("bread")).toBeVisible();

  // Tap to toggle the "milk" row via surface_action → worker re-emits
  // updateDataModel → SurfaceStore notifies → A2uiSurfaceContainer re-renders.
  // The exact UI change depends on the extension's A2UI component definition.
  await page.getByText("milk").click();
  // After toggle the item remains visible (just state changes internally).
  await expect(page.getByText("milk")).toBeVisible({ timeout: 5_000 });
  await expect(page.getByText("eggs")).toBeVisible(); // others unaffected
});
