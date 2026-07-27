/**
 * E2E: A2UI surface-based checklist rendering and toggle round-trip.
 *
 * This test verifies the live surface-ops channel end-to-end:
 *   1. The /checklist command triggers the sample-checklist extension.
 *   2. The extension emits surface_op events that SurfaceStore buffers.
 *   3. A2uiSurfaceContainer folds the ops through MessageProcessor and renders
 *      via A2uiSurface (pidroidCatalog primitives: CheckBox, Column, List).
 *   4. Checking a checkbox fires a $autoCommit surface_action Pi RPC command
 *      back to the worker, which persists the toggle.
 *
 * DOM shape (A2UI v0.9 basicCatalog with autoCommit, Phase 3):
 *   <div>                        ← CheckBox container (flex column)
 *     <div>                      ← row (flex row, align-center)
 *       <input type="checkbox">  ← checkbox input (checked = done)
 *       <label>milk</label>      ← label text
 *     </div>
 *   </div>
 *
 * We find each checkbox by ROLE with an exact accessible name, not by
 * getByLabel(): getByLabel substring-matches, and since the Chat header falls
 * back to the first user message as the session title (ChatView.tsx), a
 * `<span aria-label="Session: /checklist milk, eggs, bread">` also matches
 * bare item text like "milk" — a strict-mode violation, not a render bug.
 * Checked state is asserted directly on the input element.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("checklist surface renders checkboxes and toggles via the live channel", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for /checklist command to appear in the slash dropdown so we know
  // the sample-checklist extension has loaded.
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: /^\/checklist$/ }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // Submit the /checklist command.
  await editor.fill("/checklist milk, eggs, bread");
  // Dismiss the slash dropdown before submitting.
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");

  // The generic A2UI surface renders three CheckBox components.
  // Match by role + exact accessible name — see the header-title note above.
  const milkCheckbox = page.getByRole("checkbox", { name: "milk", exact: true });
  const eggsCheckbox = page.getByRole("checkbox", { name: "eggs", exact: true });
  const breadCheckbox = page.getByRole("checkbox", { name: "bread", exact: true });

  await expect(milkCheckbox).toBeVisible({ timeout: 10_000 });
  await expect(eggsCheckbox).toBeVisible();
  await expect(breadCheckbox).toBeVisible();

  // All items start undone (unchecked).
  await expect(milkCheckbox).not.toBeChecked();
  await expect(eggsCheckbox).not.toBeChecked();
  await expect(breadCheckbox).not.toBeChecked();

  // Click to toggle milk: fires $autoCommit surface_action → worker persists.
  await milkCheckbox.click();
  await expect(milkCheckbox).toBeChecked({ timeout: 5_000 });
  await expect(eggsCheckbox).not.toBeChecked(); // others unaffected
  await expect(breadCheckbox).not.toBeChecked();
});
