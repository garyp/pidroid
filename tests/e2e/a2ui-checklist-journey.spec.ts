/**
 * Journey: A2UI checklist toggle state survives a page reload.
 *
 * Invariants:
 *   1. After `/checklist milk, eggs`, both items appear undone (unchecked).
 *   2. Toggling milk → milk shows done (checked), eggs unchanged (unchecked).
 *   3. After page.reload(), the worker restarts, the session reloads from OPFS
 *      history, and ChecklistWidget.render re-fires via reconstructItems():
 *        - milk stays done  (checked)
 *        - eggs stays undone (unchecked)
 *   4. The surface is still interactive after reload: toggling eggs works.
 *
 * The surface is NEVER written to the JSONL session file. Persistence happens
 * via the display:false snapshot emitted in ChecklistWidget.onAction → persist()
 * → pi.sendMessage({ display: false, ... }). On reload, reconstructItems() scans
 * history() for the most-recent display:false entry and rebuilds state.
 *
 * DOM shape (A2UI v0.9 basicCatalog, Phase 3 — autoCommit + CheckBox):
 *   <div>                        ← CheckBox container (flex column)
 *     <div>                      ← row (flex row, align-center)
 *       <input type="checkbox">  ← checkbox input (checked = done)
 *       <label>milk</label>      ← label text
 *     </div>
 *   </div>
 *
 * We find each checkbox by ROLE with an exact accessible name, not by
 * getByLabel(): getByLabel substring-matches, and the Chat header's
 * first-user-message title fallback (ChatView.tsx) renders an aria-label that
 * contains the item text, which would match too.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

/**
 * Journey: Checklist renders correctly after switching away and back to the
 * session, guarding against a regression where re-materializing surface
 * history after a session rebind could crash or blank the content area.
 */
test("checklist is visible after switching away from and back to the session", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  const editor = page.getByPlaceholder(/Type a message/);

  // Wait for /checklist command so the extension is loaded.
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: /^\/checklist$/ }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // Create a checklist in session 1.
  await editor.fill("/checklist apples, bananas");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");

  const applesCheckbox = page.getByRole("checkbox", { name: "apples", exact: true });
  await expect(applesCheckbox).toBeVisible({ timeout: 10_000 });

  // Switch to a new session (session 2) via the Sessions tab.
  await page.getByRole("button", { name: "Sessions", exact: true }).click();
  await page.getByRole("button", { name: /New session/ }).click();
  await expect(page.locator("button.tab.active")).toHaveText("Chat");
  await expect(page.locator(".msg-user")).toHaveCount(0);

  // Switch back to session 1. Session 2 (empty, no messages) may not appear in
  // the list since it hasn't been persisted to OPFS yet — just wait for session 1's
  // inactive row to become visible and click it.
  await page.getByRole("button", { name: "Sessions", exact: true }).click();
  await expect(page.locator(".session-row[data-active='false']")).toBeVisible({ timeout: 5_000 });
  await page.locator(".session-row[data-active='false']").first()
    .locator(".session-row-label").click();
  await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

  // The checklist must be visible — not crashed with an error boundary fallback.
  const applesCheckboxAfterSwitch = page.getByRole("checkbox", { name: "apples", exact: true });
  await expect(applesCheckboxAfterSwitch).toBeVisible({ timeout: 10_000 });
  await expect(page.locator(".error-boundary-fallback")).not.toBeVisible();
});

test("checklist toggle state survives a session reload", async ({ page }) => {
  test.setTimeout(60_000);
  await page.goto("/");
  await waitForWorkerBoot(page);

  const editor = page.getByPlaceholder(/Type a message/);

  // Wait for /checklist command to appear in the slash dropdown so we know
  // the sample-checklist extension has loaded.
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: /^\/checklist$/ }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // Submit the /checklist command.
  await editor.fill("/checklist milk, eggs");
  await page.keyboard.press("Escape"); // dismiss slash dropdown
  await page.keyboard.press("Enter");

  // Both items should be visible as CheckBox components.
  const milkCheckbox = page.getByRole("checkbox", { name: "milk", exact: true });
  const eggsCheckbox = page.getByRole("checkbox", { name: "eggs", exact: true });

  await expect(milkCheckbox).toBeVisible({ timeout: 10_000 });
  await expect(eggsCheckbox).toBeVisible();

  // Verify initial state: both unchecked (undone).
  await expect(milkCheckbox).not.toBeChecked();
  await expect(eggsCheckbox).not.toBeChecked();

  // Toggle milk done by clicking the checkbox.
  await milkCheckbox.click();

  // milk → done (checked), eggs → unchanged (unchecked).
  await expect(milkCheckbox).toBeChecked({ timeout: 5_000 });
  await expect(eggsCheckbox).not.toBeChecked();

  // Reload the page → worker restarts → session reloads from OPFS history
  // → the display:true anchor re-renders → reconstructItems finds the
  // display:false snapshot → ChecklistWidget seeds items with milk=done.
  await page.reload();
  await waitForWorkerBoot(page);

  // After reload the surface re-materialises from reconstructItems().
  // milk must still be done (checked); eggs must still be undone (unchecked).
  const milkCheckboxAfterReload = page.getByRole("checkbox", { name: "milk", exact: true });
  const eggsCheckboxAfterReload = page.getByRole("checkbox", { name: "eggs", exact: true });

  await expect(milkCheckboxAfterReload).toBeVisible({ timeout: 15_000 });
  await expect(milkCheckboxAfterReload).toBeChecked();
  await expect(eggsCheckboxAfterReload).not.toBeChecked();

  // The surface is still interactive after reload: toggling eggs must work.
  await eggsCheckboxAfterReload.click();
  await expect(eggsCheckboxAfterReload).toBeChecked({ timeout: 5_000 });
  await expect(milkCheckboxAfterReload).toBeChecked(); // milk unchanged
});
