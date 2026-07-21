// Task 9: post-compaction token estimate + compaction reason/willRetry.
//
// A real manual compaction requires a conversation whose context exceeds
// pi-coding-agent's DEFAULT_COMPACTION_SETTINGS.keepRecentTokens (20,000
// tokens) — prepareCompaction() returns undefined ("Nothing to compact")
// otherwise, and PiDroid exposes no Pi RPC command to override that
// threshold. Building 20k+ tokens of mock-LLM conversation is impractical
// for a Playwright test, so this drives the real ChatView event handler via
// the window.__pidroidTest.fireCompactionEnd() seam (same
// _dispatchEventForTesting mechanism as fireExtensionError /
// fireCredentialPersistFailed) — a synthetic wire event shaped exactly like
// the real compaction_end payload, exercised through the real React
// component tree and DOM.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("Compaction notice", () => {
  test("shows the context estimate and (manual) label for a manual compaction", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.evaluate(() => {
      window.__pidroidTest!.fireCompactionEnd({
        reason: "manual",
        tokensBefore: 5000,
        estimatedTokensAfter: 1200,
        summary: "Summarized the earlier conversation.",
      });
    });

    const card = page.locator(".msg-compaction-summary");
    await expect(card).toBeVisible({ timeout: 10_000 });
    await expect(card).toContainText("(manual)");
    await expect(card).toContainText("context: 5000 → 1200");
    await expect(card).toContainText("Summarized the earlier conversation.");
  });

  test("labels an overflow compaction that will retry as (overflow, retrying)", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.evaluate(() => {
      window.__pidroidTest!.fireCompactionEnd({
        reason: "overflow",
        willRetry: true,
        tokensBefore: 9000,
        estimatedTokensAfter: 2000,
      });
    });

    const card = page.locator(".msg-compaction-summary");
    await expect(card).toBeVisible({ timeout: 10_000 });
    await expect(card).toContainText("(overflow, retrying)");
    await expect(card).toContainText("context: 9000 → 2000");
  });

  test("labels a threshold auto-compaction as (auto)", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.evaluate(() => {
      window.__pidroidTest!.fireCompactionEnd({
        reason: "threshold",
        tokensBefore: 18000,
        estimatedTokensAfter: 6000,
      });
    });

    const card = page.locator(".msg-compaction-summary");
    await expect(card).toBeVisible({ timeout: 10_000 });
    await expect(card).toContainText("(auto)");
    await expect(card).toContainText("context: 18000 → 6000");
  });
});
