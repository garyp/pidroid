/**
 * Journey: A2UI checklist toggle state survives a page reload.
 *
 * Invariants:
 *   1. After `/checklist milk, eggs`, both items appear undone (mark = "[ ]").
 *   2. Toggling milk → milk shows done (mark = "[x]"), eggs unchanged ("[ ]").
 *   3. After page.reload(), the worker restarts, the session reloads from OPFS
 *      history, and ChecklistWidget.render re-fires via reconstructItems():
 *        - milk stays done  ("[x]")
 *        - eggs stays undone ("[ ]")
 *   4. The surface is still interactive after reload: toggling eggs works.
 *
 * The surface is NEVER written to the JSONL session file. Persistence happens
 * via the display:false snapshot emitted in ChecklistWidget.onAction → persist()
 * → pi.sendMessage({ display: false, ... }). On reload, reconstructItems() scans
 * history() for the most-recent display:false entry and rebuilds state.
 *
 * DOM shape (A2UI v0.9 basicCatalog, no markdown renderer configured):
 *   <button>                 ← Button component
 *     <div style="flex-direction: row">  ← Row
 *       <div>[ ]</div>       ← Text(mark)  — "[ ]" or "[x]"
 *       <div>milk</div>      ← Text(label)
 *     </div>
 *   </button>
 *
 * We scope assertions to the button containing the label so "[x]" vs "[ ]"
 * is unambiguous even when multiple items share the same mark string.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("checklist toggle state survives a session reload", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  const editor = page.getByPlaceholder(/Type a message/);

  // Wait for /checklist command to appear in the slash dropdown so we know
  // the sample-checklist extension has loaded.
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "checklist" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // Submit the /checklist command.
  await editor.fill("/checklist milk, eggs");
  await page.keyboard.press("Escape"); // dismiss slash dropdown
  await page.keyboard.press("Enter");

  // Both items should be visible as undone.
  // Scope to the button containing each label to avoid strict-mode issues
  // when multiple items share the same mark string.
  const milkRow = page.locator("button").filter({ hasText: "milk" });
  const eggsRow = page.locator("button").filter({ hasText: "eggs" });

  await expect(milkRow).toBeVisible({ timeout: 10_000 });
  await expect(eggsRow).toBeVisible();

  // Verify initial state: both show "[ ]" (undone).
  await expect(milkRow).toContainText("[ ]");
  await expect(eggsRow).toContainText("[ ]");

  // Toggle milk done by clicking the button row.
  await milkRow.click();

  // milk → done, eggs → unchanged.
  await expect(milkRow).toContainText("[x]", { timeout: 5_000 });
  await expect(eggsRow).toContainText("[ ]");

  // Reload the page → worker restarts → session reloads from OPFS history
  // → the display:true anchor re-renders → reconstructItems finds the
  // display:false snapshot → ChecklistWidget seeds items with milk=done.
  await page.reload();
  await waitForWorkerBoot(page);

  // After reload the surface re-materialises from reconstructItems().
  // milk must still be done; eggs must still be undone.
  const milkRowAfterReload = page.locator("button").filter({ hasText: "milk" });
  const eggsRowAfterReload = page.locator("button").filter({ hasText: "eggs" });

  await expect(milkRowAfterReload).toBeVisible({ timeout: 15_000 });
  await expect(milkRowAfterReload).toContainText("[x]");
  await expect(eggsRowAfterReload).toContainText("[ ]");

  // The surface is still interactive after reload: toggling eggs must work.
  await eggsRowAfterReload.click();
  await expect(eggsRowAfterReload).toContainText("[x]", { timeout: 5_000 });
  await expect(milkRowAfterReload).toContainText("[x]"); // milk unchanged
});
