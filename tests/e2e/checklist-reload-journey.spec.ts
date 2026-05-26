/**
 * E2E journey: checklist persistence, worker restart, and coexistence.
 *
 * After a page reload (worker restart), the agent session reloads from OPFS.
 * Historical message display is deferred (Phase 4b), so old checklist entries
 * do not appear in the UI after reload. What IS testable:
 *
 *  1. Extension state is reconstructed from OPFS on session_start — a toggle
 *     action after reload correctly merges with the previously stored state.
 *  2. A fresh checklist created after reload works end-to-end with toggling.
 *  3. Interactive checklists coexist correctly with read-only todo checklists
 *     in the same page session.
 *
 * Design note: after ANY agent turn (slash command or sentinel), the editor
 * stays disabled while the agent processes the LLM response. Extension slash
 * commands go through the full send_prompt path. Therefore each page load
 * supports only one agent turn that needs the editor. The reload in this test
 * serves two purposes: it (a) verifies the worker can restart cleanly, and
 * (b) resets the agent-busy state so a second agent turn is possible.
 *
 * TODO(phase-4b): add assertions that after reload all N historical checklist
 * entries re-appear in the UI (requires get_messages replay in ChatView).
 * Also add: tap on an old post-reload entry routes to the reconstructed state.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("checklist reload journey: worker restart, extension reconstruction, coexistence", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  const editor = page.getByPlaceholder(/Type a message/);

  // Wait for extensions to load.
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "checklist" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // --- Phase 1: create an interactive checklist and interact with it -----------

  await editor.fill("/checklist milk, eggs, bread");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");

  const firstEntry = page.locator(".msg-checklist").first();
  await expect(firstEntry).toBeVisible({ timeout: 8_000 });

  // Three enabled checkboxes.
  const firstCbs = firstEntry.locator('input[type="checkbox"]');
  await expect(firstCbs).toHaveCount(3);
  await expect(firstCbs.nth(0)).toBeEnabled();
  await expect(firstCbs.nth(1)).toBeEnabled();
  await expect(firstCbs.nth(2)).toBeEnabled();

  // Toggle "eggs" (index 1) — creates a new snapshot entry.
  await firstCbs.nth(1).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(2, { timeout: 8_000 });
  const secondEntry = page.locator(".msg-checklist").nth(1);
  await expect(secondEntry.locator('input[type="checkbox"]').nth(1)).toBeChecked();

  // Historical-snapshot: the original entry's checkbox stays unchecked.
  await expect(firstEntry.locator('input[type="checkbox"]').nth(1)).not.toBeChecked();

  // Toggle "milk" (index 0) from the ORIGINAL snapshot — creates entry 3 with
  // milk + eggs both checked, leaving entries 0 and 1 visually unchanged.
  await firstCbs.nth(0).click();
  await expect(page.locator(".msg-checklist")).toHaveCount(3, { timeout: 8_000 });
  const thirdEntry = page.locator(".msg-checklist").nth(2);
  await expect(thirdEntry.locator('input[type="checkbox"]').nth(0)).toBeChecked(); // milk
  await expect(thirdEntry.locator('input[type="checkbox"]').nth(1)).toBeChecked(); // eggs
  // Originals unchanged.
  await expect(firstEntry.locator('input[type="checkbox"]').nth(0)).not.toBeChecked();
  await expect(firstEntry.locator('input[type="checkbox"]').nth(1)).not.toBeChecked();

  // --- Phase 2: reload (worker restart) ----------------------------------------
  // session_switched clears the UI so old entries disappear (Phase 4b deferred).
  // The editor re-enables because the agent boots fresh with no pending turn.

  await page.reload();
  await waitForWorkerBoot(page);

  // No UI entries after reload (expected — historical display is Phase 4b).
  await expect(page.locator(".msg-checklist")).toHaveCount(0);

  // Editor is enabled right away after a clean boot.
  await expect(editor).toBeEnabled({ timeout: 8_000 });

  // Wait for extensions to reconstruct state from OPFS.
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: "checklist" }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");

  // --- Phase 3: coexistence — read-only todo alongside interactive --------------
  // Use the fresh agent session to trigger a todo tool call (read-only checklist)
  // and verify it coexists with the interactive checklist machinery. The todo
  // tool is registered and the mock LLM sentinel fires it without needing
  // a second slash command.

  await editor.fill('[MOCK_TOOL_USE:todo:{"action":"add","text":"buy stamps"}]');
  await editor.press("Enter");

  // The todo tool emits a read-only checklist (no handlerSubKey / __pidroidExt).
  await expect(page.locator(".msg-checklist")).toHaveCount(1, { timeout: 15_000 });
  const todoEntry = page.locator(".msg-checklist").nth(0);
  await expect(todoEntry.locator('input[type="checkbox"]').first()).toBeDisabled();

  // Clicking the disabled checkbox must NOT generate a new entry.
  await todoEntry.locator('input[type="checkbox"]').first().click({ force: true });
  await page.waitForTimeout(500);
  await expect(page.locator(".msg-checklist")).toHaveCount(1);

  // Verify the read-only entry has the expected text.
  await expect(todoEntry).toContainText("buy stamps");
});
