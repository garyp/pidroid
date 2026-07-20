// Task 11 (Pi 0.80.4): agent_settled event plumbing + UI idle reflection.
//
// agent_settled fires once the agent is FULLY idle — after agent_end, and
// after any queued follow-ups/steering messages have drained. ChatView
// reflects this on its root element as data-agent-settled, distinct from the
// agent_end-driven isStreaming/.streaming-cursor state that chat.spec.ts
// already covers.
//
// This spec covers the agent_settled wire event -> PiRpcClient's
// isSettled/onSettled signal -> ChatView's data-agent-settled reflection.
// Gating Android foreground-service teardown on that signal is a separate,
// currently-deferred piece of work — see docs/superpowers/specs/2026-07-20-pi-0.80-migration.md
// §5 item 7 for the deferral note — and is intentionally not exercised here.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("agent_settled — UI idle reflection", () => {
  test("data-agent-settled starts true before any prompt is sent", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true");
  });

  test("a real prompt turn ends with data-agent-settled true once fully settled", async ({ page }) => {
    // The mock-LLM stream (src/stubs/llm-fetch-mock.ts) completes a turn in
    // well under a Playwright polling interval, so the transient false state
    // between agent_start and agent_settled isn't reliably observable here
    // (same reason chat.spec.ts only asserts the eventual settle, not the
    // transient .streaming-cursor appearance). The false→true transition
    // itself is covered deterministically in tests/pi-rpc-agent-settled.test.ts.
    await page.goto("/");
    await waitForWorkerBoot(page);

    const userText = "settled check";
    await page.getByPlaceholder(/Type a message/).fill(userText);
    await page.getByRole("button", { name: "Send" }).click();

    // Mock assistant reply completes the turn.
    await expect(page.getByText(/Hello! You said: settled check/)).toBeVisible({ timeout: 10_000 });

    // agent_settled (strictly after agent_end) flips it back to true once the
    // agent — including any queued follow-ups — is fully idle again.
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true", {
      timeout: 10_000,
    });
  });

  test("fireAgentSettled test-seam drives the same client.onSettled → UI path", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Drive to NOT-settled first (fireAgentStart, the agent_start counterpart)
    // so the subsequent fireAgentSettled assertion proves a real false→true
    // transition rather than a no-op re-assertion of the initial true state.
    await page.evaluate(() => {
      window.__pidroidTest!.fireAgentStart();
    });
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "false");

    // Synthetic dispatch (same _dispatchEventForTesting seam as
    // fireCompactionEnd/fireExtensionError) exercises the wire-event →
    // PiRpcClient.onSettled → ChatView reflection path without requiring a
    // full real turn to reach settlement.
    await page.evaluate(() => {
      window.__pidroidTest!.fireAgentSettled();
    });

    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true");
  });
});
