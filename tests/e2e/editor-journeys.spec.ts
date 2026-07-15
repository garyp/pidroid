/**
 * Phase 8c Task 6: Playwright journey tests for Editor behaviours.
 *
 * Covers the surviving Editor interactions:
 *   1. Slash command autocomplete shows and Enter selects
 *   2. Multi-line input with Shift+Enter (does not submit)
 *
 * Implementation notes vs plan:
 *   - Slash dropdown: uses both `.slash-dropdown` class and `role="listbox"`.
 *     Tests use the class (matches existing slash-commands.spec.ts precedent).
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("Editor journeys", () => {
  test("slash command autocomplete shows and Enter selects", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Wait for the slash command list to be populated (get_commands RPC must
    // have resolved) by verifying the dropdown shows items when "/" is typed.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    // At least the two built-in commands (/help, /clear) should be shown.
    await expect(async () => {
      const count = await page.locator(".slash-dropdown-item").count();
      expect(count).toBeGreaterThanOrEqual(2);
    }).toPass({ timeout: 5_000 });

    // Filter to a single command by typing "/cl" → /clear only
    await textarea.fill("/cl");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 3_000 });
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(1, { timeout: 3_000 });
    await expect(page.locator(".slash-dropdown-name").first()).toHaveText("/clear");

    // Press Enter — the highlighted command (/clear) should be selected and appended with a space.
    await textarea.press("Enter");

    // Dropdown gone; textarea has the selected command.
    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    const val = await textarea.inputValue();
    expect(val).toMatch(/^\/\w/);
    expect(val).toBe("/clear ");
  });

  test("Shift+Enter inserts newline without submitting", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("line1");
    // Shift+Enter should insert a newline, not submit.
    await textarea.press("Shift+Enter");
    await textarea.pressSequentially("line2");

    const val = await textarea.inputValue();
    expect(val).toContain("\n");
    expect(val).toContain("line1");
    expect(val).toContain("line2");

    // Nothing was submitted — no messages in the chat.
    await expect(page.locator(".msg-user")).toHaveCount(0);
  });
});
