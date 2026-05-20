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

// ── Timeout rationale ─────────────────────────────────────────────────────────
//
// WORKER_BOOT_TIMEOUT (90 s):
//   On Android emulator (Chromium WebView, JIT, T8 optimisation) boot is
//   ~2865 ms. On headless WebKitGTK in a container (no GPU, limited JIT, slower
//   Argon2 KDF, OPFS handle priming overhead) the same sequence takes
//   considerably longer — measurements pending, but the ~10× slowdown observed
//   on other workloads suggests 30–60 s is realistic.  90 s gives a 50% safety
//   margin above the expected worst case.
//
//   TODO(performance): baseline the container boot time and tighten this once
//   measured. See docs/performance/baseline-2026-05.md for the methodology.
//   Tracked as a known container-only slowdown.
//
// RESPONSE_TIMEOUT / TAB_TIMEOUT are kept proportional.
// ──────────────────────────────────────────────────────────────────────────────
const WORKER_BOOT_TIMEOUT = 90_000;
const RESPONSE_TIMEOUT = 30_000;
const TAB_TIMEOUT = 15_000;

/**
 * Dump __pidroidPerfTimings from the page console for post-mortem analysis.
 * Runs after each test if the timings are available.
 */
async function dumpPerfTimings(label: string): Promise<void> {
  try {
    const timings = await browser.execute(() => {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const w = window as any;
      if (!w.__pidroidPerfTimings) return null;
      return JSON.stringify(w.__pidroidPerfTimings, null, 2);
    });
    if (timings) {
      console.log(`[perf] ${label}:\n${timings}`);
    }
  } catch {
    // Non-fatal — timing dump is best-effort.
  }
}

describe("PiDroid happy path", function () {
  // The mocha timeout must exceed the longest individual assertion timeout
  // to avoid the test being killed mid-wait.
  this.timeout(120_000);

  // ── Per-test navigation ───────────────────────────────────────────────────
  //
  // Fix C: navigate to the app URL before every test so each test starts from
  // a known page URL, regardless of any navigation the previous test may have
  // triggered. We do NOT wait for React to boot here — that wait happens in
  // the first test (which has the longest timeout). For tests 2–5 the app is
  // already booted and the navigation is nearly instant.
  //
  // We use `browser.url` only (no extra waitUntil) to keep the hook fast.
  // The individual tests are responsible for waiting on the elements they need.
  beforeEach(async function () {
    await browser.url('http://tauri.localhost/');
  });

  // ── Boot ──────────────────────────────────────────────────────────────────

  it("app launches and renders the four tabs", async function () {
    // ── Step 1+2: confirm React mounted and .status element is present ─────
    // App.tsx renders <div className="status">Booting agent…</div> when
    // client===null and the Chat tab once setClient() is called. Targeting the
    // React DOM element directly avoids false positives from native WebKit
    // loading indicators that can make body.innerText non-empty before React
    // mounts. 90 s matches WORKER_BOOT_TIMEOUT — the headless container is
    // slower than the emulator (no JIT, no AES-NI for Argon2 KDF).
    await $(".status").waitForDisplayed({
      timeout: 90_000,
      timeoutMsg: "React .status element never rendered (worker boot stalled or React failed to mount?)",
    });

    // Dump perf timings so we can see where time was spent even on success.
    await dumpPerfTimings("before tab assertion");

    // ── Step 3: wait for the Chat tab (rendered when client !== null) ──────
    // Wait for the Chat tab — it's active on cold launch.
    const chatTab = await $("button.tab=Chat");
    await chatTab.waitForDisplayed({ timeout: WORKER_BOOT_TIMEOUT });

    await dumpPerfTimings("after Chat tab visible");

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
