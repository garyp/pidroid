/**
 * Journey: agent_settled / busy semantics driven by the `pidroid-local`
 * custom-streaming provider (not the SSE mock).
 *
 * Re-targets tests/e2e/agent-settled.spec.ts's "a real prompt turn ends with
 * data-agent-settled true once fully settled" onto the on-device seam
 * (streamSimple -> plugin:local-llm|generate, scripted per-event via
 * tests/e2e/fixtures/tauri-mock.ts's window.__pidroidLocalModelMock).
 *
 * agent-settled.spec.ts's own doc comment notes the mock-LLM SSE stream
 * completes a turn "in well under a Playwright polling interval", so the
 * transient false (busy) state between agent_start and agent_settled isn't
 * reliably observable through that path — it only asserts the eventual
 * settle. The pidroid-local seam does NOT have that problem: each LlmEvent is
 * driven one at a time by emitGenerateEvent() (see tauri-mock.ts's doc
 * comment on window.__pidroidLocalModelMock — generate()'s invoke() resolves
 * immediately, but the stream stays open until a terminal event is emitted),
 * so the busy window is fully under test control and this spec asserts the
 * transient false state directly, not just the eventual settle — genuinely
 * new coverage, not a mock-timing workaround.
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

test.describe("agent_settled — pidroid-local custom-streaming provider", () => {
  test("busy during a scripted local-provider stream, settled once the terminal event lands", async ({
    page,
  }) => {
    await setupLocalModelActiveAndOpenChat(page);

    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("settled check via local provider");
    await page.getByRole("button", { name: "Send" }).click();

    // The provider's streamSimple has reached the mocked generate() call —
    // the stream is open, no terminal event emitted yet.
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);

    // Busy: unlike the SSE mock path, this is deterministically observable —
    // the mock generate() call is pending until this spec emits "done".
    await expect(page.locator(".working-indicator")).toBeAttached({ timeout: 5_000 });
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "false");

    // Stream a partial reply — still busy while the stream is open.
    await emitGenerateEvent(page, 0, { type: "text_delta", text: "Working on it" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Working on it");
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "false");

    // Terminal event: settles the custom EventStream (not SSE) -> agent_end
    // -> agent_settled once fully idle.
    await emitGenerateEvent(page, 0, { type: "done" });

    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 5_000 });
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true", {
      timeout: 10_000,
    });
  });
});
