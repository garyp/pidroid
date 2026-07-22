import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// The cache-miss notice is now rendered entirely by the cache-miss extension:
// on message_end it detects a significant miss and pi.appendEntry("cache_miss_notice", miss);
// the generic factory-gated custom-entry surface path (pi-rpc-server.ts) materializes
// an A2UI surface, which the extension's widget factory fills with a Text notice.
// There is no .msg-cache-miss class anymore — assert on the rendered text.
test.describe("cache-miss notice (A2UI extension)", () => {
  test("a real two-turn cache miss renders the notice text via the extension's A2UI widget", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Turn 1 primes the cache (cacheWrite>0, promptTokens 25000). The mock reply
    // text echoes into an assistant bubble.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:10000:15000:0:primed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-assistant").filter({ hasText: "primed" })).toBeVisible({ timeout: 10_000 });

    // Turn 2 reprocesses (input 25000, cacheRead 0) → missedTokens 25000 ≥ 20k threshold.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:25000:0:0:reprocessed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-assistant").filter({ hasText: "reprocessed" })).toBeVisible({ timeout: 10_000 });

    // The notice, rendered as an A2UI Text line inside the surface container.
    await expect(page.getByText(/cache miss/i)).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText(/25k/)).toBeVisible({ timeout: 10_000 });
  });
});
