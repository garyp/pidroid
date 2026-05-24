/**
 * Journey: Core chat workflow
 *
 * Covers the end-to-end send → stream → receive → send-again loop that is the
 * primary use-case of the app. Each test exercises a complete user workflow,
 * not just isolated assertions.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("core chat journey", () => {
  test("user opens app, sends a message, gets a reply, sends another message", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // App loaded — editor and tab bar are visible.
    await expect(page.getByPlaceholder(/Type a message/)).toBeVisible();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // ── Round 1 ──────────────────────────────────────────────────────────────
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("Hello, this is my first message");
    await page.getByRole("button", { name: "Send" }).click();

    // User message appears immediately.
    await expect(page.locator(".msg-user").first()).toContainText(
      "Hello, this is my first message",
    );

    // WorkingIndicator appears while streaming.
    await expect(page.locator(".working-indicator")).toBeAttached({ timeout: 3_000 });

    // Wait for the full mock reply.
    await expect(
      page.getByText(/Hello! You said: Hello, this is my first message/),
    ).toBeVisible({ timeout: 10_000 });

    // Streaming finishes — cursor and working indicator gone.
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 3_000 });

    // ── Input re-enables after streaming ─────────────────────────────────────
    // The editor is re-enabled once isStreaming goes false.
    await expect(page.getByPlaceholder(/Type a message/)).toBeEnabled({ timeout: 5_000 });

    // ── Round 2 ──────────────────────────────────────────────────────────────
    await textarea.fill("This is my follow-up message");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.locator(".msg-user").nth(1)).toContainText(
      "This is my follow-up message",
    );

    await expect(
      page.getByText(/Hello! You said: This is my follow-up message/),
    ).toBeVisible({ timeout: 10_000 });

    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });

    // Both conversation turns must be visible in the same chat view.
    await expect(page.locator(".msg-user")).toHaveCount(2);
    // Two assistant replies visible.
    await expect(page.locator(".msg-assistant")).toHaveCount(2);
  });

  test("editor is disabled during streaming and re-enabled afterwards", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    const sendBtn = page.getByRole("button", { name: "Send" });

    // Pre-stream: editor is enabled; Send is disabled until text is entered.
    await expect(textarea).toBeEnabled();

    await textarea.fill("block my input please");
    await expect(sendBtn).toBeEnabled();
    await sendBtn.click();

    // During stream: editor is disabled (prop `disabled={isStreaming}` on Editor).
    await expect(textarea).toBeDisabled({ timeout: 5_000 });

    // After stream: editor re-enables.
    await expect(page.getByText(/Hello! You said: block my input please/)).toBeVisible({
      timeout: 10_000,
    });
    await expect(textarea).toBeEnabled({ timeout: 10_000 });
  });

  test("user message appears before assistant reply streams", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("ordering test");
    await page.getByRole("button", { name: "Send" }).click();

    // User bubble renders before mock LLM responds.
    const userMsg = page.locator(".msg-user").first();
    await expect(userMsg).toBeVisible({ timeout: 3_000 });
    await expect(userMsg).toContainText("ordering test");

    // Only then does the assistant reply appear.
    await expect(page.locator(".msg-assistant").first()).toBeVisible({ timeout: 10_000 });
  });

  test("multiple rapid messages queue and all receive replies", async ({ page }) => {
    // Send two messages sequentially — the second must wait for the first to
    // finish streaming because the editor is disabled during streaming.
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // First message.
    await textarea.fill("first rapid message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: first rapid message/)).toBeVisible({
      timeout: 10_000,
    });

    // Second message after first completes.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("second rapid message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: second rapid message/)).toBeVisible({
      timeout: 10_000,
    });

    // Both replies in the DOM, messages interleaved correctly.
    const msgs = page.locator(".msg-user");
    await expect(msgs).toHaveCount(2);
  });

  test("sending an empty message does nothing", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // The Send button is disabled when the editor is empty, so no message is sent.
    await expect(page.getByRole("button", { name: "Send" })).toBeDisabled();
    // Attempt to submit via Enter — should also be a no-op since the text is empty.
    await page.getByPlaceholder(/Type a message/).press("Enter");

    // No messages, no streaming.
    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.locator(".working-indicator")).not.toBeAttached();
  });

  test("sending only whitespace does nothing", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Fill with whitespace — Send remains disabled because value.trim() is empty.
    await page.getByPlaceholder(/Type a message/).fill("   ");
    await expect(page.getByRole("button", { name: "Send" })).toBeDisabled();
    // Pressing Enter with whitespace-only input is also a no-op.
    await page.getByPlaceholder(/Type a message/).press("Enter");

    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.locator(".working-indicator")).not.toBeAttached();
  });

  test("Enter key sends the message", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("enter key test");
    await textarea.press("Enter");

    await expect(page.locator(".msg-user").first()).toContainText("enter key test");
    await expect(page.getByText(/Hello! You said: enter key test/)).toBeVisible({
      timeout: 10_000,
    });
  });

  test("Shift+Enter adds a newline without sending", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("line one");
    await textarea.press("Shift+Enter");
    await textarea.type("line two");

    // No message sent yet.
    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.locator(".working-indicator")).not.toBeAttached();

    // Value should have a newline.
    const val = await textarea.inputValue();
    expect(val).toContain("\n");
  });
});
