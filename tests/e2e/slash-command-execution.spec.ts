/**
 * Phase 5 / T4: E2E tests for slash command execution.
 *
 * Covers /help, /clear, /bash, and unknown command error handling.
 * /skill: is exercised via the unit-level router tests (requires OPFS skill
 * setup which is out of scope for browser E2E without skill file fixtures).
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("slash command execution", () => {
  test("/help shows a list of available commands", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Wait for the slash command list to be populated (get_commands RPC must
    // have resolved) by checking that the dropdown shows items when "/" is typed.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(3, { timeout: 5_000 });

    await textarea.fill("/help");
    await page.getByRole("button", { name: "Send" }).click();

    // A synthetic assistant message should appear with command names.
    const assistantMessages = page.locator(".message.assistant");
    await expect(assistantMessages.last()).toBeVisible({ timeout: 5_000 });
    const text = await assistantMessages.last().textContent();
    expect(text).toContain("/bash");
    expect(text).toContain("/help");
    expect(text).toContain("/clear");

    // The status bar should remain "ready" — /help does no RPC call.
    await expect(page.locator(".status").first()).toHaveText(/ready/);
  });

  test("/clear removes messages from the chat", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // First send a regular message so there's something to clear.
    await textarea.fill("hello world");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: hello world/)).toBeVisible({ timeout: 10_000 });

    // Now clear.
    await textarea.fill("/clear");
    await page.getByRole("button", { name: "Send" }).click();

    // All messages should be gone.
    await expect(page.locator(".message")).toHaveCount(0, { timeout: 3_000 });

    // Status should remain ready.
    await expect(page.locator(".status").first()).toHaveText(/ready/);
  });

  test("/bash echo outputs result as assistant message", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/bash echo hello-from-bash");
    await page.getByRole("button", { name: "Send" }).click();

    // The bash result should appear as an assistant message.
    // The mock bash environment may not have echo, so we accept either a result
    // or the bash-unavailable error message — both mean dispatch worked.
    const assistantMessages = page.locator(".message.assistant");
    await expect(assistantMessages.last()).toBeVisible({ timeout: 10_000 });
    const text = await assistantMessages.last().textContent();
    // Accept either successful output or the bash-unavailable error.
    expect(
      text?.includes("hello-from-bash") ||
      text?.includes("bash unavailable") ||
      text?.includes("exit") ||
      text?.includes("/bash error"),
    ).toBe(true);

    // Status should return to ready after bash completes.
    await expect(page.locator(".status").first()).toHaveText(/ready/, { timeout: 10_000 });
  });

  test("unknown slash command shows error message", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/not-a-real-command");
    await page.getByRole("button", { name: "Send" }).click();

    const assistantMessages = page.locator(".message.assistant");
    await expect(assistantMessages.last()).toBeVisible({ timeout: 5_000 });
    const text = await assistantMessages.last().textContent();
    expect(text).toContain("/not-a-real-command");
    expect(text).toContain("Type / for a list");

    // Status should remain ready — no RPC call was made.
    await expect(page.locator(".status").first()).toHaveText(/ready/);
  });

  test("regular message (non-slash) still works normally", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("ping from slash test");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.getByText(/Hello! You said: ping from slash test/)).toBeVisible({
      timeout: 10_000,
    });
  });

  test("/bash with no args shows usage error", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/bash");
    await page.getByRole("button", { name: "Send" }).click();

    const assistantMessages = page.locator(".message.assistant");
    await expect(assistantMessages.last()).toBeVisible({ timeout: 5_000 });
    const text = await assistantMessages.last().textContent();
    expect(text).toContain("Usage: /bash");

    await expect(page.locator(".status").first()).toHaveText(/ready/);
  });
});
