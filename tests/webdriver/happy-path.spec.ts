// Tauri WebDriver happy-path integration test.
//
// This spec exercises the real Tauri desktop shell end-to-end:
//   real WebView → real Tauri IPC → real Rust backend → real agent worker
//
// It is the only test layer where JS ↔ Rust IPC is exercised without any
// mocking. The LLM is still mocked (PIDROID_MOCK_LLM=1) so no network access
// or API key is needed.
//
// Platform notes:
//   - Linux: requires WebKitWebDriver + a compiled debug binary.
//   - Android: NOT supported by tauri-driver (desktop-only). Use the
//     `test:android` suite for Android WebView coverage.
//
// Run with: npm run test:webdriver

const WORKER_BOOT_TIMEOUT = 30_000; // cold start on first run can be slow
const RESPONSE_TIMEOUT = 15_000;
const TAB_TIMEOUT = 10_000;

describe("PiDroid happy path", function () {
  this.timeout(60_000);

  // ── Boot ──────────────────────────────────────────────────────────────────

  it("app launches and renders the four tabs", async function () {
    // Wait for the Chat tab — it's active on cold launch.
    const chatTab = await $("button.tab=Chat");
    await chatTab.waitForDisplayed({ timeout: WORKER_BOOT_TIMEOUT });

    const sessionsTab = await $("button.tab=Sessions");
    await sessionsTab.waitForDisplayed({ timeout: TAB_TIMEOUT });

    const settingsTab = await $("button.tab=Settings");
    await settingsTab.waitForDisplayed({ timeout: TAB_TIMEOUT });

    const diagnosticsTab = await $("button.tab=Diagnostics");
    await diagnosticsTab.waitForDisplayed({ timeout: TAB_TIMEOUT });
  });

  it("agent worker is ready (status indicator shows 'ready')", async function () {
    // The .status element transitions from "Booting agent…" → "ready" once
    // the worker has finished its init sequence (Stronghold, OPFS, runtime).
    await browser.waitUntil(
      async () => {
        const statusEl = await $(".status");
        const text = await statusEl.getText();
        return text.toLowerCase().includes("ready");
      },
      {
        timeout: WORKER_BOOT_TIMEOUT,
        timeoutMsg: "Agent worker did not reach 'ready' state within timeout",
        interval: 500,
      },
    );
  });

  // ── Tab navigation ────────────────────────────────────────────────────────

  it("can switch to Settings tab and back to Chat", async function () {
    const settingsTab = await $("button.tab=Settings");
    await settingsTab.click();

    // Settings view renders the API key inputs
    const anthropicInput = await $('input[placeholder="anthropic API key"]');
    await anthropicInput.waitForDisplayed({ timeout: TAB_TIMEOUT });

    // Switch back to Chat
    const chatTab = await $("button.tab=Chat");
    await chatTab.click();

    // Message input reappears
    const msgInput = await $('textarea[placeholder*="Type a message"]');
    await msgInput.waitForDisplayed({ timeout: TAB_TIMEOUT });
  });

  it("can switch to Sessions tab", async function () {
    const sessionsTab = await $("button.tab=Sessions");
    await sessionsTab.click();

    // Either "No sessions yet" (fresh install) or session rows — either is valid.
    await browser.waitUntil(
      async () => {
        try {
          const noSessions = await $("*=No sessions yet");
          if (await noSessions.isDisplayed()) return true;
        } catch {
          // not found — check for rows instead
        }
        try {
          const rowCount = await browser.execute(
            () => document.querySelectorAll(".session-row").length,
          );
          return rowCount > 0;
        } catch {
          return false;
        }
      },
      {
        timeout: TAB_TIMEOUT,
        timeoutMsg: "Sessions tab did not render expected content",
        interval: 300,
      },
    );

    // Switch back to Chat for the next test
    const chatTab = await $("button.tab=Chat");
    await chatTab.click();
  });

  // ── Chat flow ─────────────────────────────────────────────────────────────

  it("sending a chat message produces a mock response", async function () {
    // Ensure we are on the Chat tab and the worker is ready.
    const chatTab = await $("button.tab=Chat");
    await chatTab.click();

    await browser.waitUntil(
      async () => {
        const statusEl = await $(".status");
        const text = await statusEl.getText();
        return text.toLowerCase().includes("ready");
      },
      {
        timeout: WORKER_BOOT_TIMEOUT,
        timeoutMsg: "Worker not ready before send",
        interval: 500,
      },
    );

    // Type message.
    const input = await $('textarea[placeholder*="Type a message"]');
    await input.waitForDisplayed({ timeout: TAB_TIMEOUT });
    await input.setValue("hello from webdriver");

    // Submit.
    const sendBtn = await $("button=Send");
    await sendBtn.click();

    // User message echoed in the conversation.
    await browser.waitUntil(
      async () => {
        const bodyText = await browser.execute(() => document.body.innerText);
        return String(bodyText).includes("hello from webdriver");
      },
      {
        timeout: TAB_TIMEOUT,
        timeoutMsg: "User message not found in conversation",
        interval: 300,
      },
    );

    // Mock LLM response arrives (the mock echoes back "Hello! You said: <msg>").
    await browser.waitUntil(
      async () => {
        const bodyText = await browser.execute(() => document.body.innerText);
        return String(bodyText).includes("Hello! You said: hello from webdriver");
      },
      {
        timeout: RESPONSE_TIMEOUT,
        timeoutMsg: "Mock LLM response did not appear within timeout",
        interval: 500,
      },
    );

    // Status returns to ready after streaming completes.
    await browser.waitUntil(
      async () => {
        const statusEl = await $(".status");
        const text = await statusEl.getText();
        return text.toLowerCase().includes("ready");
      },
      {
        timeout: RESPONSE_TIMEOUT,
        timeoutMsg: "Status did not return to 'ready' after response",
        interval: 500,
      },
    );
  });
});
