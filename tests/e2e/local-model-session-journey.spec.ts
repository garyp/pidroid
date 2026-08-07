/**
 * Journey: session persistence/lifecycle with `pidroid-local` ACTIVE.
 *
 * Re-targets the highest-value behaviors from
 * tests/e2e/session-persistence-journey.spec.ts (worker-restart resume) and
 * tests/e2e/session-lifecycle-journey.spec.ts (independent session
 * histories) onto the on-device provider seam
 * (`src/extensions-default/local-model-provider.ts`'s `streamSimple` ->
 * `plugin:local-llm|generate`, scripted via
 * tests/e2e/fixtures/tauri-mock.ts's `window.__pidroidLocalModelMock` — see
 * tests/e2e/local-model-journey.spec.ts for the original setup this reuses,
 * lifted into tests/e2e/fixtures/local-model-helpers.ts).
 *
 * Runs against the same "chromium-local-model" project/dev server as
 * local-model-settings.spec.ts / local-model-journey.spec.ts (PIDROID_E2E=1
 * baked catalog) — see playwright.config.ts's LOCAL_MODEL_PORT comment.
 *
 * Both session-persistence-journey.spec.ts and session-lifecycle-journey.spec.ts
 * use `page.reload()` as the E2E stand-in for a worker restart (Playwright has
 * no foreground-service re-host seam); this spec does the same.
 *
 * AGENTS.md bug shapes this closes for the pidroid-local provider
 * specifically (nothing previously exercised these for this provider):
 *   - worker-restart gap: does the session/active-model selection actually
 *     survive a full worker teardown+reboot, not just an in-memory
 *     unmount/remount?
 *   - re-apply path gap: local-model-provider.ts's `loadedModelId` is closed
 *     over PER EXTENSION-FACTORY INSTANCE (recreated on every worker boot —
 *     see that file's top-of-factory doc comment), so a fresh worker must
 *     re-invoke `plugin:local-llm|load_model` on its first post-restart
 *     generate() call rather than silently (and incorrectly) assuming the
 *     model is still loaded into a now-gone native engine instance.
 *   - persistence cycle gap: LocalModelSection.tsx's own "ready" (downloaded)
 *     UI state reconstructs correctly across a restart even when
 *     `list_downloads()` reports nothing for the slot — see
 *     `reconcileFromOnDiskRecord`'s doc comment in that file. Field report:
 *     Android's DownloadManager row for a completed download can go
 *     stale/disappear independently of the app (this plugin renames the
 *     completed file off the path DownloadManager itself tracks, so e.g.
 *     clearing the entry from the system Downloads UI removes the row
 *     without touching the real file) — a user could download a model, chat
 *     with it successfully, and still see Settings offer to download it
 *     again.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import {
  LOCAL_LLM_PROVIDER_ID,
  QWEN_0_6B_ID,
  EDITOR_PLACEHOLDER,
  setupLocalModelActiveAndOpenChat,
  getGenerateCallCount,
  getTauriCallCount,
  emitGenerateEvent,
} from "./fixtures/local-model-helpers";

const LOAD_MODEL_CMD = "plugin:local-llm|load_model";

test.describe("local-model session journey: pidroid-local active across a worker restart", () => {
  test("session resumes, pidroid-local stays selected, and load_model re-fires (lazy-reload path) after a worker restart", async ({
    page,
  }) => {
    // ── Setup: pidroid-local selected as the active provider/model ────────
    await setupLocalModelActiveAndOpenChat(page);

    // ── Pre-restart turn ───────────────────────────────────────────────────
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("before restart local turn");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);

    // The lazy load_model call happens before the FIRST generate() call ever
    // reaches the mock (ensureModelLoaded is awaited first) — confirm it
    // fired exactly once so far, on this fresh worker.
    await expect.poll(() => getTauriCallCount(page, LOAD_MODEL_CMD)).toBe(1);

    await emitGenerateEvent(page, 0, { type: "text_delta", text: "Reply before restart" });
    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Reply before restart");
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // Session now exists on disk (JSONL created on first prompt).
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // ── Worker restart (page.reload() — see module doc comment) ───────────
    await page.reload();
    await waitForWorkerBoot(page);

    // __pidroidTauriCalls resets on navigation (tauri-mock.ts's IIFE
    // reruns), so a fresh count of 0 here is the pre-condition for the
    // "re-fires exactly once" assertion below to mean anything.
    await expect.poll(() => getTauriCallCount(page, LOAD_MODEL_CMD)).toBe(0);

    // Session resumed: the pre-restart message is visible in Chat without
    // any extra navigation (same property session-persistence-journey.spec.ts's
    // "chat messages from the previous session are visible ... after page
    // reload" test asserts for the mock-LLM path).
    await expect(page.locator(".msg-user").getByText("before restart local turn")).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.locator(".msg-assistant").getByText("Reply before restart")).toBeVisible({
      timeout: 5_000,
    });

    // Session list still shows exactly one session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // pidroid-local is STILL the active provider/model after restart (the
    // re-apply path: Settings re-fetches get_current_settings on mount).
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator("#settings-provider")).toHaveValue(LOCAL_LLM_PROVIDER_ID, { timeout: 5_000 });
    await expect(page.locator("#settings-model")).toHaveValue(QWEN_0_6B_ID, { timeout: 5_000 });

    // The Local model section's OWN "ready" bookkeeping also survives the
    // restart — it still shows Delete (downloaded), not Download, even
    // though tauri-mock.ts's list_downloads() mock state resets to empty on
    // every navigation (see LocalModelSection.tsx's reconcileFromOnDiskRecord:
    // this device's own localStorage record of the verified download is what
    // recovers "ready" here, independent of any list_downloads() row —
    // exactly the real-world case where Android's DownloadManager row for a
    // completed download goes stale/missing while the file itself, and the
    // chat session actively using it, are both still fine).
    await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 10_000 });

    // ── Post-restart turn: proves the lazy-reload path ─────────────────────
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await textarea.fill("after restart local turn");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);

    // load_model fires AGAIN on this new worker instance — the previous
    // worker's `loadedModelId` closure is gone; a silently-skipped reload
    // here would mean generate() hits a native engine with no model loaded.
    await expect.poll(() => getTauriCallCount(page, LOAD_MODEL_CMD)).toBe(1);

    await emitGenerateEvent(page, 0, { type: "text_delta", text: "Reply after restart" });
    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Reply after restart");
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
  });

  test("creating a new session while pidroid-local is active keeps histories independent and the provider wired for both", async ({
    page,
  }) => {
    await setupLocalModelActiveAndOpenChat(page);

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("session one local message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);
    await emitGenerateEvent(page, 0, { type: "text_delta", text: "Session one local reply" });
    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Session one local reply");
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // New session via Sessions tab.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // New session has no messages bled in from session one.
    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.getByText("Session one local reply")).toHaveCount(0);

    // pidroid-local is STILL the wired provider for the new session — a
    // fresh generate() call is reached (call index 1: same worker instance,
    // no restart here, so the mock's call counter keeps incrementing).
    await textarea.fill("session two local message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(2);
    await emitGenerateEvent(page, 1, { type: "text_delta", text: "Session two local reply" });
    await emitGenerateEvent(page, 1, { type: "done" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Session two local reply");

    // Switch back to session one — its own message is visible, session
    // two's is not (independent histories).
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
    await page.locator(".session-row[data-active='false']").first().locator(".session-row-label").click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });
    await expect(page.getByText("Session one local reply")).toBeVisible({ timeout: 5_000 });
    await expect(page.getByText("Session two local reply")).toHaveCount(0);
  });
});
