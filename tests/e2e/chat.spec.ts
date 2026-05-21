import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("chat", () => {
  test("sending a prompt produces a streamed mock response", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const userText = "ping from playwright";
    await page.getByPlaceholder(/Type a message/).fill(userText);
    await page.getByRole("button", { name: "Send" }).click();

    // User message echo
    await expect(page.getByText(userText, { exact: false })).toBeVisible();

    // Mock assistant reply
    await expect(page.getByText(/Hello! You said: ping from playwright/)).toBeVisible({
      timeout: 10_000,
    });

    // Streaming indicator clears (cursor unmounts when isStreaming goes false)
    await expect(page.locator(".streaming-cursor")).toHaveCount(0, { timeout: 10_000 });
  });

  test("switching sessions clears the previous message list", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Round 1
    await page.getByPlaceholder(/Type a message/).fill("alpha");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: alpha/)).toBeVisible({ timeout: 10_000 });

    // New session via Sessions tab
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // The previous assistant reply must not bleed into the new session
    await expect(page.getByText(/Hello! You said: alpha/)).toHaveCount(0);
  });
});
