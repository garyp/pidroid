// Task 6: Playwright E2E for prompt-cache-miss notices.
//
// (a) Seam render: fires the cache_miss_notice event directly via the
//     fireCacheMissNotice test seam and asserts the .msg-cache-miss card
//     renders with the expected text. Deterministic — no worker-side cache
//     bookkeeping involved. This is the guaranteed proof of rendering.
//
// (b) Real two-turn path: drives an actual cache-write turn followed by a
//     cache-miss turn through the mock-LLM MOCK_CACHE sentinel (see
//     src/stubs/llm-fetch-mock.ts) so the worker's real detectCacheMiss
//     (src/agent/cache-miss.ts) fires a genuine cache_miss_notice event, then
//     verifies the #show-cache-miss-notices setting suppresses future notices.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("cache-miss notice", () => {
  test("renders a cache-miss notice card from a fired event", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await page.evaluate(() =>
      window.__pidroidTest!.fireCacheMissNotice({
        missedTokens: 12000,
        missedCost: 0.04,
        idleMs: 1000,
        modelChanged: false,
      }),
    );
    const card = page.locator(".msg-cache-miss");
    await expect(card).toBeVisible({ timeout: 10_000 });
    await expect(card).toContainText(/cache miss/i);
    await expect(card).toContainText("12k");
  });

  test("emits a notice on a real two-turn cache miss, and the setting suppresses it", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // Turn 1 writes to cache (input=10000, cacheWrite=15000, promptTokens=25000,
    // reportedCache becomes true). Turn 2 reprocesses tokens instead of reading
    // from cache (cacheRead=0, input=25000) → missedTokens = min(25000,25000) - 0
    // = 25000, above the 20,000-token significant-miss threshold → a real
    // cache_miss_notice fires.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:10000:15000:0:primed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-assistant").last()).toContainText("primed", { timeout: 10_000 });

    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:25000:0:0:reprocessed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-assistant").last()).toContainText("reprocessed", { timeout: 10_000 });
    await expect(page.locator(".msg-cache-miss")).toHaveCount(1, { timeout: 10_000 });

    // Turn off the setting; a fresh miss must NOT produce a notice.
    //
    // NOTE: cache_miss_notice cards are ephemeral local ChatView state (like
    // compaction_summary cards, see ChatView.tsx's "cache_miss_notice" event
    // handler) — they are not part of session-entry persistence, so switching
    // tabs unmounts/remounts ChatView and the card set resets to whatever the
    // reloaded session naturally contains (i.e. none). That is by-design
    // behaviour shared with the other synthetic notice cards in this codebase
    // and is not the thing under test here — the assertion below verifies the
    // setting suppresses NEW notices post-toggle, using the reset baseline of
    // 0 rather than assuming the pre-toggle card survives the round trip.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.locator("#show-cache-miss-notices").setChecked(false);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 5_000 });
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator(".msg-cache-miss")).toHaveCount(0);

    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:25000:0:0:again]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-assistant").last()).toContainText("again", { timeout: 10_000 });
    // The setting is off, so this cache-miss-worthy turn must NOT produce a notice.
    await expect(page.locator(".msg-cache-miss")).toHaveCount(0);
  });
});
