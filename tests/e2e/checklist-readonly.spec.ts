/**
 * E2E: when the todo extension runs an add action, the resulting checklist
 * custom entry renders with disabled (read-only) checkboxes.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("todo tool emits a read-only checklist entry", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for extension commands to load (proxy for all extensions having loaded,
  // including the todo tool that the sentinel triggers).
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "redo" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  await editor.fill('[MOCK_TOOL_USE:todo:{"action":"add","text":"buy milk"}]');
  await editor.press("Enter");

  // Wait for the checklist entry to appear in chat.
  const checklistRow = page.locator(".msg-checklist").first();
  await expect(checklistRow).toBeVisible({ timeout: 15_000 });

  // The checkbox inside should be present and disabled (read-only — no
  // handlerSubKey in the data emitted by the todo extension).
  const cb = checklistRow.locator('input[type="checkbox"]').first();
  await expect(cb).toBeVisible();
  await expect(cb).toBeDisabled();

  // Clicking the disabled checkbox should NOT generate a new checklist entry.
  await cb.click({ force: true });
  await page.waitForTimeout(500);
  await expect(page.locator(".msg-checklist")).toHaveCount(1);
});
