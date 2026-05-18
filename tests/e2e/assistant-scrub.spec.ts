import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// This spec runs against the leak-key Vite server (PIDROID_MOCK_LEAK_KEY=1),
// which makes the mock LLM append a fake Anthropic key to every reply.
// The test asserts that the Pi RPC server's scrubDelta call redacts it before
// the text reaches the UI — verifying assistant-side credential scrubbing.
test("assistant-emitted credentials are redacted in streamed reply", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  const fakeKey = "sk-ant-AAAAAAAAAAAAAAAAAAAAAAA";
  await page.getByPlaceholder(/Type a message/).fill("hello");
  await page.getByRole("button", { name: "Send" }).click();

  // Wait for the assistant reply to appear.
  await expect(page.getByText(/Hello! You said:/)).toBeVisible({ timeout: 10_000 });

  // The redaction placeholder must be visible in the streamed reply.
  await expect(page.getByText("[REDACTED]", { exact: false })).toBeVisible();

  // The raw fake key must not have leaked through to the UI.
  await expect(page.getByText(fakeKey, { exact: false })).toHaveCount(0);
});
