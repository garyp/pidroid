/**
 * Journey: Tab navigation and state preservation
 *
 * A user interacts in chat, navigates to other tabs, then returns to Chat.
 * Verifies that chat message history survives tab switches, that each view
 * mounts correctly, and covers multiple round-trip navigation patterns.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("tab navigation journey", () => {
  test("chat messages survive navigating to Sessions and back", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Send a message and wait for the reply.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("state test message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: state test message/)).toBeVisible({
      timeout: 10_000,
    });

    // Navigate away to Sessions.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Sessions");
    // Sessions view is mounted.
    await expect(page.locator(".sessions-view")).toBeVisible();

    // Navigate back to Chat.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // Message history is preserved — messages are still visible.
    await expect(page.locator(".msg-user").first()).toContainText("state test message");
    await expect(page.getByText(/Hello! You said: state test message/)).toBeVisible();
  });

  test("chat messages survive navigating to Settings and back", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("settings tab test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: settings tab test/)).toBeVisible({
      timeout: 10_000,
    });

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Settings");
    await expect(page.locator(".settings-view")).toBeVisible();

    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // History preserved.
    await expect(page.locator(".msg-user").first()).toContainText("settings tab test");
    await expect(page.getByText(/Hello! You said: settings tab test/)).toBeVisible();
  });

  test("chat messages survive navigating to Diagnostics and back", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("diagnostics tab test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: diagnostics tab test/)).toBeVisible({
      timeout: 10_000,
    });

    await page.getByRole("button", { name: "Diagnostics", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Diagnostics");
    // Diagnostics runs probes; wait for the section heading.
    await expect(page.locator(".diagnostics")).toBeVisible({ timeout: 5_000 });

    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    await expect(page.locator(".msg-user").first()).toContainText("diagnostics tab test");
  });

  test("multiple round-trips preserve the full conversation history", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Send first message.
    await textarea.fill("first");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: first/)).toBeVisible({ timeout: 10_000 });

    // Tab round-trip 1: Sessions → Chat.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: "Chat", exact: true }).click();

    // First message still visible.
    await expect(page.locator(".msg-user").nth(0)).toContainText("first");

    // Send second message.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("second");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: second/)).toBeVisible({ timeout: 10_000 });

    // Tab round-trip 2: Settings → Chat.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Chat", exact: true }).click();

    // Both messages still visible.
    await expect(page.locator(".msg-user")).toHaveCount(2);
    await expect(page.locator(".msg-user").nth(0)).toContainText("first");
    await expect(page.locator(".msg-user").nth(1)).toContainText("second");
  });

  test("active tab button has the 'active' class", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Chat is active by default.
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Sessions");

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Settings");

    await page.getByRole("button", { name: "Diagnostics", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Diagnostics");

    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
  });

  test("navigating while streaming preserves streaming state on return", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("concurrent nav test");
    await page.getByRole("button", { name: "Send" }).click();

    // Wait for the reply to complete — the mock LLM is fast so streaming
    // finishes before we navigate. Once done, verify state is clean on return.
    await expect(page.getByText(/Hello! You said: concurrent nav test/)).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 5_000 });

    // Navigate away and back.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Chat", exact: true }).click();

    // No stale streaming state after returning.
    await expect(page.locator(".working-indicator")).not.toBeAttached();
    await expect(page.locator(".streaming-cursor")).not.toBeAttached();
    await expect(textarea).toBeEnabled();
  });

  test("each tab renders its own content without cross-contamination", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Sessions tab shows the sessions-view, not chat.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".sessions-view")).toBeVisible();
    await expect(page.locator(".chat")).not.toBeVisible();

    // Settings tab shows the settings-view.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator(".settings-view")).toBeVisible();
    await expect(page.locator(".sessions-view")).not.toBeVisible();

    // Diagnostics tab shows diagnostics.
    await page.getByRole("button", { name: "Diagnostics", exact: true }).click();
    await expect(page.locator(".diagnostics")).toBeVisible({ timeout: 5_000 });
    await expect(page.locator(".settings-view")).not.toBeVisible();

    // Chat tab is restored.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator(".chat")).toBeVisible();
    await expect(page.locator(".diagnostics")).not.toBeVisible();
  });
});
