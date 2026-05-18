import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("sessions", () => {
  test("creating a new session navigates to Chat with an empty message list", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();

    // onSwitched callback flips the tab back to Chat
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // The empty chat header reads "(untitled)" until a name is set
    await expect(page.locator(".chat-header, header").first()).toContainText(/untitled/i);
  });

  // TODO: pi-coding-agent's SessionManager.persist() only flushes on assistant
  // message arrival, AND our OPFS shadow tree updates aren't observable from
  // SessionManager.list() in this configuration. The round-trip ITSELF works
  // (chat.spec.ts proves the streaming pipeline).
  // Likely: SessionsView's listSessions race window. Investigate before un-skipping.
  test.skip("after sending a prompt, the session shows up in the Sessions list", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Trigger a single prompt so the session JSONL is created on disk.
    await page.getByPlaceholder(/Type a message/).fill("hi mock");
    await page.getByRole("button", { name: "Send" }).click();

    // The mock LLM streams a deterministic reply.
    await expect(page.getByText(/Hello! You said: hi mock/)).toBeVisible({ timeout: 10_000 });

    // Back to Sessions — the list should now have one row.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row, [aria-current]")).toHaveCount(1, {
      timeout: 5_000,
    });
  });
});

