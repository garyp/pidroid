/**
 * Journey: Input states
 *
 * The message input's behavior in all states: idle, streaming (agent running),
 * after streaming completes, and after an error. What can and cannot the user
 * do in each state?
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("input states journey", () => {
  test("idle state: editor is enabled and accepts text", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    const sendBtn = page.getByRole("button", { name: "Send" });

    // Editor is enabled in idle state; Send is disabled until text is entered.
    await expect(textarea).toBeEnabled();

    // Can type in the editor.
    await textarea.fill("idle state test");
    await expect(textarea).toHaveValue("idle state test");
    // Send is enabled once there is text.
    await expect(sendBtn).toBeEnabled();

    // No working indicator or streaming cursor in idle state.
    await expect(page.locator(".working-indicator")).not.toBeAttached();
    await expect(page.locator(".streaming-cursor")).not.toBeAttached();
  });

  test("streaming state: editor is disabled while agent is running", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    await textarea.fill("trigger streaming");
    await page.getByRole("button", { name: "Send" }).click();

    // During streaming, editor is disabled.
    // The mock LLM is fast but the disabled state is synchronous on send.
    await expect(textarea).toBeDisabled({ timeout: 5_000 });

    // WorkingIndicator is present during streaming.
    await expect(page.locator(".working-indicator")).toBeAttached({ timeout: 3_000 });

    // Status indicator shows "agent is thinking…".
    await expect(page.locator(".status.streaming")).toBeAttached({ timeout: 3_000 });
  });

  test("post-streaming state: editor re-enables after agent completes", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    await textarea.fill("complete my stream");
    await page.getByRole("button", { name: "Send" }).click();

    // Wait for streaming to finish.
    await expect(page.getByText(/Hello! You said: complete my stream/)).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 3_000 });

    // Editor is re-enabled in post-stream state.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // Can type and send another message.
    await textarea.fill("follow-up after stream");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: follow-up after stream/)).toBeVisible({
      timeout: 10_000,
    });
  });

  test("error state: editor re-enables after a Pi RPC error", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Signal the mock LLM (running in the worker) to throw on the next call.
    // BroadcastChannel is available in both the main page and dedicated workers,
    // so this flag crosses the thread boundary without going through Tauri IPC.
    await page.evaluate(() => {
      new BroadcastChannel("pidroid-test-llm").postMessage({ type: "failOnce" });
    });

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("trigger an error");
    await page.getByRole("button", { name: "Send" }).click();

    // The mock throws, so the normal echo reply must NOT appear — this proves
    // we hit the error path rather than silently succeeding.
    await expect(page.getByText(/Hello! You said: trigger an error/)).not.toBeAttached({
      timeout: 10_000,
    });

    // After the error the worker emits agent_end, which must reset isStreaming
    // and re-enable the editor.
    await expect(textarea).toBeEnabled({ timeout: 15_000 });
  });

  test("streaming state badge disappears after stream completes", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("badge test");
    await page.getByRole("button", { name: "Send" }).click();

    // Wait for streaming badge to appear.
    await expect(page.locator(".status.streaming")).toBeAttached({ timeout: 5_000 });

    // Wait for stream to complete.
    await expect(page.getByText(/Hello! You said: badge test/)).toBeVisible({
      timeout: 10_000,
    });

    // Streaming badge must go away.
    await expect(page.locator(".status.streaming")).not.toBeAttached({ timeout: 10_000 });
  });

  test("editor input value is cleared after sending", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("message to send and clear");
    await page.getByRole("button", { name: "Send" }).click();

    // Editor should be cleared after send.
    await expect(textarea).toHaveValue("", { timeout: 5_000 });
  });

  test("user cannot submit while streaming (Send button is disabled)", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    const sendBtn = page.getByRole("button", { name: "Send" });

    await textarea.fill("first message to lock input");
    await sendBtn.click();

    // While streaming, Send button is disabled (editor has `disabled={isStreaming}`
    // which also disables the button inside it).
    await expect(textarea).toBeDisabled({ timeout: 5_000 });

    // Stream completes — both re-enable.
    await expect(page.getByText(/Hello! You said: first message to lock input/)).toBeVisible({
      timeout: 10_000,
    });
    await expect(textarea).toBeEnabled({ timeout: 10_000 });
  });

  // TODO: implement interrupt button (client.abort() exists but has no UI affordance yet).
  // These tests specify the expected behaviour — they will fail until the button is added.
  test("interrupt button is visible while the agent is streaming", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("trigger streaming for interrupt test");
    await page.getByRole("button", { name: "Send" }).click();

    // While the agent is running a Stop / Interrupt button must be visible.
    await expect(
      page.getByRole("button", { name: /stop|interrupt/i }),
    ).toBeVisible({ timeout: 5_000 });
  });

  test("clicking the interrupt button stops streaming and re-enables the input", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("trigger streaming for abort test");
    await page.getByRole("button", { name: "Send" }).click();

    // Wait for the streaming state to begin.
    await expect(textarea).toBeDisabled({ timeout: 5_000 });

    // Click the interrupt button.
    await page.getByRole("button", { name: /stop|interrupt/i }).click();

    // After abort: streaming cursor gone, working indicator gone, editor re-enabled.
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 5_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
  });

  test("input clears and re-enables after each message in a two-turn conversation", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Turn 1.
    await textarea.fill("turn one");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(textarea).toHaveValue("", { timeout: 3_000 });
    await expect(page.getByText(/Hello! You said: turn one/)).toBeVisible({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // Turn 2.
    await textarea.fill("turn two");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(textarea).toHaveValue("", { timeout: 3_000 });
    await expect(page.getByText(/Hello! You said: turn two/)).toBeVisible({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
  });
});
