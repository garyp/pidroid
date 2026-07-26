/**
 * Journey: core multi-turn chat through the `pidroid-local` custom-streaming
 * provider — the wire-level echo of the prefix-delta contract.
 *
 * Re-targets tests/e2e/core-chat-journey.spec.ts's "sends a message, gets a
 * reply, sends another message" onto the on-device seam. The interesting
 * property here isn't UI text (already covered by
 * tests/e2e/local-model-journey.spec.ts) — it's the WIRE SHAPE of the second
 * `plugin:local-llm|generate` call: `toLocalLlmRequest`
 * (src/agent/local-llm/request-mapping.ts) maps pi-ai's `Context.messages`
 * 1:1 into `LocalLlmRequest.messages`, so the second turn's request must
 * carry the first turn's user message AND assistant reply as a genuine
 * PREFIX, with the second turn's user message appended after — the same
 * prefix-delta contract docs/architecture/local-llm.md documents, echoed
 * here at the transport boundary via
 * window.__pidroidLocalModelMock.getGenerateCalls() (tests/e2e/fixtures/tauri-mock.ts).
 *
 * Runs against the "chromium-local-model" project (see playwright.config.ts's
 * LOCAL_MODEL_PORT comment).
 */
import { test, expect } from "./fixtures/setup";
import {
  EDITOR_PLACEHOLDER,
  setupLocalModelActiveAndOpenChat,
  getGenerateCallCount,
  emitGenerateEvent,
} from "./fixtures/local-model-helpers";

interface RecordedLlmMessage {
  role: "user" | "assistant" | "toolResult";
  text?: string;
  toolCallId?: string;
  toolName?: string;
  argsJson?: string;
  resultJson?: string;
}

test.describe("core multi-turn chat: pidroid-local wire-level prefix-delta echo", () => {
  test("the second generate() call's messages extend the first turn's, in order", async ({ page }) => {
    await setupLocalModelActiveAndOpenChat(page);

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);

    // ── Turn 1 ──────────────────────────────────────────────────────────────
    await textarea.fill("first turn message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);
    await emitGenerateEvent(page, 0, { type: "text_delta", text: "Turn one reply" });
    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Turn one reply");
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // ── Turn 2 ──────────────────────────────────────────────────────────────
    await textarea.fill("second turn message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(2);
    await emitGenerateEvent(page, 1, { type: "text_delta", text: "Turn two reply" });
    await emitGenerateEvent(page, 1, { type: "done" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Turn two reply");

    // ── Wire-level assertion ────────────────────────────────────────────────
    const calls = await page.evaluate(() => window.__pidroidLocalModelMock.getGenerateCalls());
    const call0Messages = calls[0].messages as RecordedLlmMessage[];
    const call1Messages = calls[1].messages as RecordedLlmMessage[];

    // The second call's messages must be strictly longer — it carries turn
    // one's full exchange plus the new user message.
    expect(call1Messages.length).toBeGreaterThan(call0Messages.length);

    // The first call's messages are a genuine PREFIX of the second call's —
    // not just "somewhere in there": this is the prefix-delta contract, not
    // an unordered superset.
    expect(call1Messages.slice(0, call0Messages.length)).toEqual(call0Messages);

    // user1, assistant1, user2 are present, and in that order.
    const idxUser1 = call1Messages.findIndex((m) => m.role === "user" && m.text === "first turn message");
    const idxAssistant1 = call1Messages.findIndex((m) => m.role === "assistant" && m.text === "Turn one reply");
    const idxUser2 = call1Messages.findIndex((m) => m.role === "user" && m.text === "second turn message");

    expect(idxUser1, "first turn's user message must be present").toBeGreaterThanOrEqual(0);
    expect(idxAssistant1, "first turn's assistant reply must be present").toBeGreaterThan(idxUser1);
    expect(idxUser2, "second turn's user message must be present").toBeGreaterThan(idxAssistant1);
  });
});
