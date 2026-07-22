// Task 8: cache-hit rate + reasoning tokens in the footer.
//
// Drives a real session through the mock-LLM path with a scripted usage
// payload (MOCK_CACHE sentinel — see src/stubs/llm-fetch-mock.ts) so that
// WireSessionStats.cacheReadTokens/inputTokens/reasoningTokens are populated
// end-to-end (worker → Pi RPC → ChatView → Footer), and asserts the footer
// renders the computed cache-hit percentage and reasoning token readout.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("Footer cache-hit readout", () => {
  test("shows cache hit % and reasoning tokens once session stats include cache usage", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // cacheReadTokens=80, inputTokens=20, reasoningTokens=5
    // → hit rate = round(100 * 80 / (80 + 20)) = 80%
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:80:20:0:5:Hello from cache test]");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.locator(".msg-assistant")).toContainText("Hello from cache test", {
      timeout: 10_000,
    });

    // Footer stats poll every 2s (see ChatView's fetchSessionStats interval),
    // so give the readout a generous window to appear after the turn ends.
    const cacheReadout = page.locator("[data-testid='cache-hit']");
    await expect(cacheReadout).toBeVisible({ timeout: 10_000 });
    await expect(cacheReadout).toContainText("cache 80%");
    await expect(cacheReadout).toContainText("r5");
  });

  test("hides the cache readout when there are no prompt tokens yet", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Before any turn, stats.cacheReadTokens + stats.inputTokens === 0, so
    // cacheHitPct() returns undefined and the readout should not render.
    await expect(page.locator("[data-testid='ctx-pct']")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator("[data-testid='cache-hit']")).not.toBeAttached();
  });
});
