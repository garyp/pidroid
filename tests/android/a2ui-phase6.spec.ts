/**
 * Android emulator tests for Phase 6: out-of-chat slot surfaces + overlays.
 *
 * Exercises the full slot lifecycle on a real Android WebView:
 *   1. slot_surface_claim/release events emitted by SlotRuntime in the worker
 *      travel through worker-tauri-proxy → worker-tauri-host → SlotSurfaceStore
 *      on the main thread and trigger React re-renders of SlotPanel.
 *   2. OverlayPanel appears when slot="overlay" is claimed and disappears after
 *      the overlay widget resolves (user taps Confirm/Cancel).
 *   3. SlotRuntime.reset() is triggered on session switch, which releases all
 *      active slots and removes SlotPanel from the DOM.
 *
 * These tests are mandatory per AGENTS.md because both SlotRuntime
 * (src/agent/widgets/slot-runtime.ts) and pi-rpc-server.ts changed in Phase 6.
 * Unit tests and Playwright are not sufficient — the slot_surface_claim /
 * slot_surface_release Pi RPC events cross a real Wry MessagePort, and
 * structured-clone behaviour + CSP differ in Android WebView 148.
 *
 * Lifecycle: force-stop + clear data per run (same as all other Android specs).
 * SYSTEM_ALERT_WINDOW is denied so App.tsx falls back to the in-process worker,
 * which has full Pi RPC support. The mock LLM (PIDROID_MOCK_LLM=1, set globally
 * in tests/android/global-setup.ts) is NOT needed here — /slot-demo and
 * /overlay-demo are handled entirely by the extension handler; no LLM call.
 */

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Boot helpers
// ---------------------------------------------------------------------------

/**
 * Boot the app to a known clean state.
 * Denies SYSTEM_ALERT_WINDOW so App.tsx uses the in-process worker (full Pi
 * RPC support). Returns the CDP port once the worker boot marker is confirmed.
 */
async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView.
  // Forces App.tsx to fall back to the in-process worker path, which has full
  // Pi RPC support (slot_surface_claim/release events, surface_op events, etc.).
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();

  // Wait for the initial WebView CDP socket.
  await waitFor(
    0,
    async () => {
      try {
        await forwardWebViewCdp();
        return true;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket (initial)" },
  );

  // Wait for the agent worker boot marker (confirms SessionManager + extensions
  // are initialised — including sample-slot-widget). 90s timeout accommodates
  // the 15s AgentService fallback path + in-process worker boot (~20s worst case).
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );

  // Re-acquire a fresh CDP port now that the full worker boot is confirmed.
  return waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 10_000, pollMs: 500, label: "WebView CDP socket (post-boot)" },
  );
}

/**
 * Wait until the Pi RPC test-seam helpers required by this spec are available
 * AND the /slot-demo and /overlay-demo commands have been registered in the
 * worker's extension runtime.
 *
 * Gates:
 *   1. sendPrompt is available (PiRpcClient wired up).
 *   2. isWorkerReady() — session_switched received.
 *   3. /slot-demo appears in __pidroidTest.getCommands() — confirms
 *      sample-slot-widget extension finished loading.
 *
 * Gate 3 is required before calling sendPrompt("/slot-demo …") so the
 * Pi coding agent's extension runner has the handler registered. Without it
 * the agent would not recognise the command.
 */
async function waitForTestSeam(cdpPort: number): Promise<void> {
  // Gate 1: sendPrompt is available (PiRpcClient wired up).
  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(
        p,
        "page",
        "typeof window.__pidroidTest?.sendPrompt === 'function'",
      )) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "sendPrompt available on test seam" },
  );

  // Gate 2: isWorkerReady() — session_switched received, extensions registered.
  await waitFor(
    cdpPort,
    async (p) => {
      const ready = (await evaluateInTarget(
        p,
        "page",
        "window.__pidroidTest?.isWorkerReady() === true",
      )) as boolean;
      return ready ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "worker ready (session_switched received)" },
  );

  // Gate 3: /slot-demo command is in the worker's command list. The extension
  // host loads OPFS bundles asynchronously after session_switched, so
  // isWorkerReady() can be true before /slot-demo is registered. We must wait
  // for it to appear before submitting, otherwise routeSlashCommand falls
  // through to "Unknown command: /slot-demo".
  // Diagnostic: log commands once after Gate 2 passes, then poll for /slot-demo.
  const diagnosticJson = (await evaluateInTarget(
    cdpPort,
    "page",
    `(async () => {
      try {
        const cmds = await window.__pidroidTest.getCommands();
        return JSON.stringify((cmds || []).map(c => c.name));
      } catch (e) { return JSON.stringify({error: String(e)}); }
    })()`,
  )) as string;
  console.log("[a2ui-phase6] commands immediately after isWorkerReady:", diagnosticJson);

  // Dump logcat to capture any [pidroid] extension load errors from the worker.
  const logcat = await dumpLogcat();
  const pidroidLines = logcat.split("\n").filter((l) => l.includes("[pidroid]") || l.includes("builtin extension") || l.includes("extension load errors"));
  console.log("[a2ui-phase6] logcat [pidroid] lines:\n" + (pidroidLines.length ? pidroidLines.join("\n") : "(none)"));

  await waitFor(
    cdpPort,
    async (p) => {
      const json = (await evaluateInTarget(
        p,
        "page",
        `(async () => {
          try {
            const cmds = await window.__pidroidTest.getCommands();
            return JSON.stringify((cmds || []).map(c => c.name));
          } catch (e) { return JSON.stringify({error: String(e)}); }
        })()`,
      )) as string;
      try {
        const names = JSON.parse(json) as string[];
        if (names.length > 0) console.log("[a2ui-phase6] poll getCommands:", json);
        return names.includes("/slot-demo") ? true : undefined;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "/slot-demo registered in worker commands" },
  );

}

// ---------------------------------------------------------------------------
// Inline page scripts
// ---------------------------------------------------------------------------

/**
 * Wait until a CSS selector matches a visible element in the DOM (polls every
 * 200ms). Returns 'found' or throws on timeout.
 */
const WAIT_FOR_SELECTOR = (selector: string, timeoutMs = 15_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (el) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Selector ' + ${JSON.stringify(selector)} + ' not found after ${timeoutMs}ms. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Wait until a CSS selector is NO LONGER present in the DOM.
 * Returns 'gone' or throws on timeout.
 */
const WAIT_FOR_SELECTOR_GONE = (selector: string, timeoutMs = 8_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return 'gone';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Selector ' + ${JSON.stringify(selector)} + ' still present after ${timeoutMs}ms. InnerText: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Wait for text to appear in the DOM (polls every 200ms).
 * Returns 'found' or throws on timeout.
 */
const WAIT_FOR_TEXT = (text: string, timeoutMs = 10_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    if (document.body.innerText.includes(${JSON.stringify(text)})) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Text ' + ${JSON.stringify(text)} + ' not found in DOM after ${timeoutMs}ms. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Click the button that matches has-text (partial match).
 */
const CLICK_BUTTON_WITH_TEXT = (text: string): string => `
(async () => {
  const buttons = [...document.querySelectorAll('button')];
  const match = buttons.find(b => (b.textContent || '').includes(${JSON.stringify(text)}));
  if (!match) {
    throw new Error('No button with text ' + ${JSON.stringify(text)} + ' found. Body: ' + document.body.innerText.slice(0, 500));
  }
  match.click();
  return 'clicked';
})()
`.trim();

/**
 * Navigate to the Sessions tab then back to Chat. Uses the tab bar buttons.
 * The Sessions tab is identified by its aria-label or text label.
 */
const NAVIGATE_TO_SESSIONS_AND_BACK = `
(async () => {
  // Find the Sessions tab button. Try aria-label first, then text content.
  const findTab = (label) => {
    const buttons = [...document.querySelectorAll('button, [role="tab"]')];
    return buttons.find(b =>
      (b.getAttribute('aria-label') || '').toLowerCase().includes(label) ||
      (b.textContent || '').toLowerCase().includes(label)
    );
  };

  const sessionsTab = findTab('sessions');
  if (!sessionsTab) {
    throw new Error('Sessions tab not found. Body: ' + document.body.innerText.slice(0, 300));
  }
  sessionsTab.click();
  await new Promise(r => setTimeout(r, 500));

  const chatTab = findTab('chat');
  if (!chatTab) {
    throw new Error('Chat tab not found after navigating to Sessions. Body: ' + document.body.innerText.slice(0, 300));
  }
  chatTab.click();
  await new Promise(r => setTimeout(r, 300));
  return 'navigated';
})()
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui Phase 6 slot surfaces + overlay (Android)", () => {
  let cdpPort = 0;

  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  // ── Test 1 ──────────────────────────────────────────────────────────────
  // Boot the app and wait for the worker to be fully ready (extensions loaded).
  // A green boot without uncaught errors is the baseline for the slot tests.
  it(
    "app boots and worker starts without uncaught errors",
    async () => {
      cdpPort = await bootApp();
      await waitForTestSeam(cdpPort);

      const log = await dumpLogcat();
      const uncaught = log
        .split("\n")
        .filter((l) => /E Tauri\/Console.*Uncaught/.test(l))
        .filter((l) => !l.includes("WebSocket connection"))
        .join("\n");

      expect(uncaught, `Worker uncaught errors during boot:\n${uncaught}`).toBe("");
      expect(log.includes(AGENT_WORKER_BOOT_MARKER), "worker boot marker missing").toBe(true);
    },
    120_000,
  );

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // Submit /slot-demo above and verify SlotPanel renders in the DOM.
  //
  // Exercises:
  //   - routeSlashCommand → executeCommand (in worker)
  //   - SlotRuntime.setSlot → emitClaim → slot_surface_claim Pi RPC event
  //   - slot_surface_claim event crossing worker<->main MessagePort (Wry proxy)
  //   - SlotSurfaceStore buffering the claim
  //   - SlotPanel (slot="above-chat") re-rendering via useSyncExternalStore
  //   - A2uiSurfaceContainer rendering the counter widget tree
  //
  // If slot_surface_claim events are dropped (CSP, structured-clone, or proxy
  // gap), the DOM will have no .slot-panel element and the assertion fails.
  it(
    "/slot-demo above renders SlotPanel with counter widget",
    async () => {
      // cdpPort was set in Test 1 (same app boot).
      // Send /slot-demo above via the Pi RPC test seam (bypasses React editor
      // simulation, which is fragile on Android due to synthetic event timing).
      // waitForTestSeam gate 3 already confirmed /slot-demo is registered in the
      // worker, so the extension handler will fire immediately.
      await evaluateInTarget(
        cdpPort,
        "page",
        "window.__pidroidTest.sendPrompt('/slot-demo above')",
      );

      // Wait for SlotPanel to render with the above-chat slot class.
      // The SlotPanel component renders: <div class="slot-panel slot-above-chat">
      const slotFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".slot-panel.slot-above-chat", 20_000),
      )) as string;
      expect(slotFound, ".slot-panel.slot-above-chat should appear in the DOM").toBe("found");

      // Verify the counter widget content rendered inside the slot.
      // makeCounterFactory("Above") renders Text("Above: 0") and Button("+1").
      const textFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("Above:", 10_000),
      )) as string;
      expect(textFound, '"Above:" text should be visible inside the slot panel').toBe("found");

      // Diagnostic: log slot_surface_claim lines from logcat.
      const log = await dumpLogcat();
      const claimLines = log
        .split("\n")
        .filter((l) => l.includes("slot_surface_claim") || l.includes("SlotRuntime"))
        .join("\n");
      console.log("[a2ui-phase6] slot claim logcat lines:", claimLines || "(none)");
    },
    60_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // Click the "+1" button on the slot widget and verify interactive updates.
  //
  // Exercises:
  //   - Button click → surface_action (from A2uiSurfaceContainer → Pi RPC)
  //   - surface_action crossing main→worker MessagePort
  //   - SlotRuntime.dispatchAction → widget.onAction → surface.setData
  //   - surface_op event flowing back to the main thread and updating the DOM
  //
  // This test distinguishes "slot renders once" from "the full interactive
  // channel is alive end-to-end on real Android WebView".
  it(
    "+1 button on slot widget fires surface_action and updates counter",
    async () => {
      // The slot panel from Test 2 is still present (same app boot, no reset).
      // Click the "+1" button.
      const clickResult = (await evaluateInTarget(
        cdpPort,
        "page",
        CLICK_BUTTON_WITH_TEXT("+1"),
      )) as string;
      expect(clickResult).toBe("clicked");

      // After click the counter should increment from 0 to 1.
      // makeCounterFactory renders Text(`Above: ${count}`) after increment.
      const counterUpdated = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("Above: 1", 10_000),
      )) as string;
      expect(counterUpdated, '"Above: 1" should appear after tapping +1').toBe("found");
    },
    30_000,
  );

  // ── Test 4 ──────────────────────────────────────────────────────────────
  // Submit /overlay-demo and verify OverlayPanel renders, then resolves.
  //
  // Exercises:
  //   - SlotRuntime.custom → slot="overlay" claim event
  //   - OverlayPanel rendering the overlay-backdrop div
  //   - Button click sending surface_action "confirm"
  //   - SlotRuntime done() → emitRelease → slot_surface_release event
  //   - OverlayPanel disappearing (DOM removed) after release
  it(
    "/overlay-demo renders overlay-backdrop and dismisses on Confirm",
    async () => {
      // Send /overlay-demo via the Pi RPC test seam. Gate 3 in waitForTestSeam
      // confirmed /slot-demo is registered; sample-slot-widget registers both
      // commands together, so /overlay-demo is ready too.
      await evaluateInTarget(
        cdpPort,
        "page",
        "window.__pidroidTest.sendPrompt('/overlay-demo')",
      );

      // Wait for the overlay-backdrop to appear.
      const overlayFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".overlay-backdrop", 20_000),
      )) as string;
      expect(overlayFound, ".overlay-backdrop should appear for /overlay-demo").toBe("found");

      // Verify "Are you sure?" text is visible in the overlay.
      const questionFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("Are you sure?", 5_000),
      )) as string;
      expect(questionFound, '"Are you sure?" should be in the overlay').toBe("found");

      // Click the "Confirm" button — fires surface_action "confirm" →
      // SlotRuntime.done("confirmed") → slot_surface_release event.
      const confirmClick = (await evaluateInTarget(
        cdpPort,
        "page",
        CLICK_BUTTON_WITH_TEXT("Confirm"),
      )) as string;
      expect(confirmClick).toBe("clicked");

      // The overlay-backdrop must disappear after the release event.
      const overlayGone = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR_GONE(".overlay-backdrop", 10_000),
      )) as string;
      expect(overlayGone, ".overlay-backdrop should disappear after Confirm").toBe("gone");
    },
    60_000,
  );

  // ── Test 5 ──────────────────────────────────────────────────────────────
  // Navigate to Sessions tab and back; verify SlotRuntime.reset() clears the
  // slot-above-chat panel that was set in Test 2 (SC7: session switch clears).
  //
  // Exercises:
  //   - ChatView unmount/remount on tab switch → SlotRuntime.reset() (or
  //     session_switched listener clearing all slots)
  //   - All slot_surface_release events emitted by reset()
  //   - SlotSurfaceStore processing the releases
  //   - SlotPanel returning null (no surfaces for slot)
  it(
    "session-switch (tab navigate) clears slot surfaces via SlotRuntime.reset() (SC7)",
    async () => {
      // Ensure the slot panel is present before navigating (sanity check).
      // It was set in Test 2 and no clear was issued.
      const slotBeforeNav = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".slot-panel.slot-above-chat", 5_000),
      )) as string;
      expect(slotBeforeNav, ".slot-panel.slot-above-chat should be present before session switch").toBe("found");

      // Navigate to Sessions tab and immediately back to Chat.
      const navResult = (await evaluateInTarget(
        cdpPort,
        "page",
        NAVIGATE_TO_SESSIONS_AND_BACK,
      )) as string;
      expect(navResult).toBe("navigated");

      // After navigating back, the slot panel should be gone.
      // SlotRuntime.reset() (called on session_switched or ChatView unmount)
      // emits release events for all active slots, clearing SlotSurfaceStore.
      const slotGone = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR_GONE(".slot-panel.slot-above-chat", 10_000),
      )) as string;
      expect(slotGone, ".slot-panel.slot-above-chat should be removed after session switch (SC7)").toBe("gone");
    },
    40_000,
  );
});
