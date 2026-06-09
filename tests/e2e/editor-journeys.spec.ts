/**
 * Phase 8c Task 6: Playwright journey tests for Editor behaviours.
 *
 * Covers the key Editor interactions added in Tasks 1–4:
 *   1. Slash command autocomplete shows and Enter selects
 *   2. `!cmd` runs bash (visible) and shows BashExecutionBlock
 *   3. `!!cmd` runs bash silently — NO user bubble, NO bash block
 *   4. Multi-line input with Shift+Enter (does not submit)
 *
 * Implementation notes vs plan:
 *   - BashExecutionBlock uses className "msg-bash" (not "msg-bash-exec" as the
 *     plan template suggested). Selector updated accordingly.
 *   - Test 3 (!!cmd): Task 1 chose silent-execution — `onBashSend` discards the
 *     result entirely. No ChatEntry is pushed for `!!cmd`, so neither `.msg-user`
 *     nor `.msg-bash` should appear. The plan's expectation of a bash block was
 *     wrong; updated to assert absence of both.
 *   - Slash dropdown: uses both `.slash-dropdown` class and `role="listbox"`.
 *     Tests use the class (matches existing slash-commands.spec.ts precedent).
 *
 * Bash in E2E: WASM modules are served via `/wasm/<name>` (same-origin static
 * assets from the Vite dev server). However, the WASM runtime (JSPI, wash) may
 * not be available in the Playwright Chromium build, so bash execution can fail.
 * `!cmd` pushes a `bash_exec` ChatEntry immediately (before bash runs,
 * streaming:true), so `.msg-bash` is visible even when the underlying bash
 * execution fails or errors. Test 2 is therefore feasible — it checks that the
 * block renders with the command text, and accepts any output content (including
 * error messages from a missing WASM env).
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
    // At least the three built-in commands (/bash, /help, /clear) should be shown.
    await expect(async () => {
      const count = await page.locator(".slash-dropdown-item").count();
      expect(count).toBeGreaterThanOrEqual(3);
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

  test("! prefix runs bash and shows BashExecutionBlock", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("!echo hello");
    await textarea.press("Enter");

    // ChatView pushes the bash_exec entry immediately (streaming: true) before
    // the WASM bash finishes, so the block is visible very quickly regardless
    // of whether the underlying exec succeeds or fails.
    const block = page.locator(".msg-bash");
    await expect(block).toBeVisible({ timeout: 5_000 });

    // The command text is rendered in the header span.
    await expect(block.locator(".bash-command")).toContainText("echo hello");

    // No user message bubble — the !cmd path bypasses onSend.
    await expect(page.locator(".msg-user")).toHaveCount(0);
  });

  test("!! prefix runs bash silently with no visible messages", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("!!echo hidden");
    await textarea.press("Enter");

    // Wait briefly for the silent bash to complete (it runs but produces no UI).
    await page.waitForTimeout(1000);

    // No user message bubble — !!cmd passes hidden:true so the raw command is
    // not pushed as a chat entry.
    await expect(page.locator(".msg-user")).toHaveCount(0, { timeout: 3_000 });

    // No bash execution block either — Task 1 chose silent-execution (option a):
    // onBashSend runs client.sendBash and discards the result entirely.
    await expect(page.locator(".msg-bash")).toHaveCount(0, { timeout: 3_000 });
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
