/**
 * E2E test for Item 1: image attachment reaches the LLM request.
 *
 * Simulates a clipboard paste of a synthetic PNG image into the Editor,
 * sends the prompt, then asserts that the LLM request contained images by
 * checking the mock LLM's response text (which echoes "[images:N]" when the
 * request body included image blocks).
 *
 * The mock LLM runs in the worker; worker globalThis is not accessible from
 * window context, so the image count is surfaced via the echo response text.
 * This exercises the full data path: UI paste → ChatView → sendPrompt(images)
 * → Pi RPC → worker → currentSession.prompt({ images }) → LLM request.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

/** Minimal 1×1 transparent PNG as base64. */
const TINY_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/** Build a script that dispatches a synthetic paste event with a PNG image. */
function buildPasteImageScript(base64: string): string {
  return `(function pasteImage(base64) {
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    const blob = new Blob([bytes], { type: 'image/png' });
    const dt = new DataTransfer();
    const file = new File([blob], 'paste.png', { type: 'image/png' });
    dt.items.add(file);
    const textarea = document.querySelector('textarea');
    if (!textarea) throw new Error('textarea not found');
    const ev = new ClipboardEvent('paste', { clipboardData: dt, bubbles: true });
    textarea.dispatchEvent(ev);
  })(${JSON.stringify(base64)})`;
}

test("pasted image is forwarded to the LLM request body", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Paste the synthetic image into the editor
  await page.evaluate(buildPasteImageScript(TINY_PNG_BASE64));

  // Give the FileReader in Editor.tsx a tick to process
  await page.waitForTimeout(100);

  // The thumbnail preview should appear in the Editor
  const thumbnail = page.locator("img[alt='pasted']");
  await expect(thumbnail).toBeVisible({ timeout: 3000 });

  // Type a prompt text and send
  await page.getByPlaceholder(/Type a message/).fill("describe this image");
  await page.getByRole("button", { name: "Send" }).click();

  // The mock LLM echoes "[images:N]" when the request body contained image
  // blocks. Assert that the assistant reply contains "[images:1]", confirming
  // the image reached the LLM request via the full production data path.
  await expect(page.getByText(/\[images:1\]/)).toBeVisible({ timeout: 10_000 });
});
