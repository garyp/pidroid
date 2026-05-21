import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Send a prompt and wait for the mock LLM reply so a session JSONL exists. */
async function sendPromptAndWait(
  page: import("@playwright/test").Page,
  text: string,
): Promise<void> {
  await page.getByPlaceholder(/Type a message/).fill(text);
  await page.getByRole("button", { name: "Send" }).click();
  await expect(page.getByText(new RegExp(`Hello! You said: ${text}`))).toBeVisible({
    timeout: 10_000,
  });
  // Wait for streaming to finish so the session JSONL is fully flushed.
  // .streaming-cursor unmounts when isStreaming goes false — absence = done.
  await expect(page.locator(".streaming-cursor")).toHaveCount(0, { timeout: 10_000 });
}

/** Open the Sessions tab and wait for loading to finish. */
async function openSessionsTab(page: import("@playwright/test").Page): Promise<void> {
  await page.getByRole("button", { name: "Sessions", exact: true }).click();
  await expect(page.locator(".sessions-view")).toBeVisible();
  await expect(page.locator(".sessions-loading")).toHaveCount(0, { timeout: 5_000 });
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

test.describe("session tree view", () => {
  test("shows New session button and no error on first load", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await openSessionsTab(page);

    await expect(page.locator(".new-session-btn")).toBeVisible({ timeout: 3_000 });
    await expect(page.locator(".sessions-error")).toHaveCount(0);
  });

  test("created session appears in the tree at depth 0", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await sendPromptAndWait(page, "hello tree test");

    await openSessionsTab(page);

    const rows = page.locator(".session-row");
    await expect(rows).toHaveCount(1, { timeout: 5_000 });

    // The single root session must be at depth 0.
    const depth = await rows.first().getAttribute("data-depth");
    expect(depth).toBe("0");
  });

  test("forked session is indented under its parent (depth 1)", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create the initial session by sending a prompt.
    await sendPromptAndWait(page, "hello fork tree test");

    // Open Sessions tab.
    await openSessionsTab(page);
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Fork the active session.
    await page.getByRole("button", { name: "Session actions" }).first().click();
    await expect(page.getByRole("menu")).toBeVisible();
    await page.getByRole("menuitem").filter({ hasText: "Fork (at leaf)" }).click();

    // onSwitched navigates back to Chat.
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

    // Return to Sessions — both parent and child should appear.
    await openSessionsTab(page);
    const rows = page.locator(".session-row");
    await expect(rows).toHaveCount(2, { timeout: 5_000 });

    // Collect data-depth attributes for all rows.
    const depths = await rows.evaluateAll((els) =>
      els.map((el) => Number(el.getAttribute("data-depth"))),
    );

    // One session must be at depth 0 (parent) and one at depth 1 (child).
    expect(depths).toContain(0);
    expect(depths).toContain(1);

    // Also verify via padding-left: the child's paddingLeft must be greater than
    // the parent's paddingLeft.
    const paddings = await rows.evaluateAll((els) =>
      els.map((el) => parseInt(window.getComputedStyle(el).paddingLeft, 10)),
    );
    const minPadding = Math.min(...paddings);
    const maxPadding = Math.max(...paddings);
    expect(maxPadding).toBeGreaterThan(minPadding);
  });

  test("chevron collapses and expands children", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await sendPromptAndWait(page, "hello collapse test");

    await openSessionsTab(page);
    await page.getByRole("button", { name: "Session actions" }).first().click();
    await expect(page.getByRole("menu")).toBeVisible();
    await page.getByRole("menuitem").filter({ hasText: "Fork (at leaf)" }).click();

    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

    await openSessionsTab(page);
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });

    // Find the parent row (depth 0) and click its chevron to collapse.
    const parentRow = page.locator('.session-row[data-depth="0"]');
    const chevron = parentRow.locator('[role="button"]');
    await chevron.click();

    // After collapsing, only the parent row should be visible.
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 3_000 });

    // Expand again.
    await chevron.click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 3_000 });
  });
});
