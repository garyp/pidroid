/**
 * E2E: interactive checklist round-trip and historical-snapshot semantics.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("user can create and toggle items in an interactive checklist", async ({ page }) => {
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

  // Create a checklist.
  await editor.fill("/checklist milk, eggs, bread");
  // Dismiss the slash dropdown before submitting.
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");

  // Wait for the first checklist entry.
  const firstEntry = page.locator(".msg-checklist").first();
  await expect(firstEntry).toBeVisible({ timeout: 8_000 });

  // It should have 3 enabled checkboxes.
  const checkboxes = firstEntry.locator('input[type="checkbox"]');
  await expect(checkboxes).toHaveCount(3);
  for (let i = 0; i < 3; i++) {
    await expect(checkboxes.nth(i)).toBeEnabled();
    await expect(checkboxes.nth(i)).not.toBeChecked();
  }

  // Tap the "eggs" checkbox (index 1).
  await checkboxes.nth(1).click();

  // A NEW checklist entry should appear with eggs toggled.
  await expect(page.locator(".msg-checklist")).toHaveCount(2, { timeout: 8_000 });
  const newEntry = page.locator(".msg-checklist").nth(1);
  await expect(newEntry.locator('input[type="checkbox"]').nth(1)).toBeChecked();

  // Historical-snapshot semantics: tap a checkbox in the OLDEST entry; a
  // NEW entry should appear (current state: eggs done + milk done),
  // while the original entry's checkboxes stay visually unchanged.
  await firstEntry.locator('input[type="checkbox"]').nth(0).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(3, { timeout: 8_000 });
  const thirdEntry = page.locator(".msg-checklist").nth(2);
  await expect(thirdEntry.locator('input[type="checkbox"]').nth(0)).toBeChecked(); // milk
  await expect(thirdEntry.locator('input[type="checkbox"]').nth(1)).toBeChecked(); // eggs
  // Original entry's checkboxes are unchanged (snapshot).
  await expect(firstEntry.locator('input[type="checkbox"]').nth(0)).not.toBeChecked();
  await expect(firstEntry.locator('input[type="checkbox"]').nth(1)).not.toBeChecked();
});
