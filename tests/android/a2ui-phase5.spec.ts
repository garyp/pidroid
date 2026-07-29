/**
 * Android emulator verification for A2UI Phase 5 function-call expressions
 * and action.functionCall.
 *
 * Mirror of tests/e2e/a2ui-phase5.spec.ts for the real Android WebView.
 * Exercises the /format extension command and verifies:
 *
 *   1. Formatting surface renders: "1,234" (formatNumber) appears in the DOM.
 *   2. openUrl button visible and clickable without crashing.
 *      window.open assertion SKIPPED — window.open in Android WebView may
 *      open an Intent rather than a new tab; not reliably spy-able via CDP.
 *      The SC2 Playwright test (window.open spy) is the authoritative check.
 *   3. No new S→C surface ops after clicking the openUrl button.
 *
 * Phase 5 modifies src/agent/widgets/tree.ts (ButtonAction union) and
 * src/agent/worker.ts (sample-formatting registration) — per AGENTS.md,
 * changes to src/agent/** mandate Android emulator verification.
 */

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  awaitInitialCdpSocket,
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
import { SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Boot helpers (verbatim from a2ui-phase4.spec.ts)
// ---------------------------------------------------------------------------

/**
 * Boot the app to a known clean state.
 * Denies SYSTEM_ALERT_WINDOW so App.tsx uses the in-process worker (full Pi
 * RPC support, including surface_op events and surface_action commands).
 * Returns the CDP port once the worker boot marker is confirmed.
 */
async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView.
  // Forces App.tsx to fall back to the in-process worker path, which has full
  // Pi RPC support (surface_op events, surface_action commands, etc.).
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();

  // Wait for the initial WebView CDP socket.
  await awaitInitialCdpSocket();

  // Wait for the agent worker boot marker (confirms SessionManager + extensions
  // are initialised — including sample-formatting). 90s timeout accommodates the
  // 15s AgentService fallback path + in-process worker boot (~20s worst case).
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
 * AND the /format command has been registered in the worker's extension runtime.
 *
 * Gates:
 *   1. sendPrompt is available (PiRpcClient wired up).
 *   2. isWorkerReady() — session_switched received.
 *   3. /format appears in __pidroidTest.getCommands() — confirms the extension
 *      finished loading and ChatView's get_commands result reflects it.
 *
 * Without gate 3 the slash router fires before the command is in
 * slashCommandInfos, producing "Unknown command: /format".
 */
async function waitForTestSeam(cdpPort: number): Promise<void> {
  // Gate 1: sendPrompt is available (PiRpcClient wired up).
  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(
        p,
        "page",
        SEAM_WIRED_EXPR,
      )) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "test seam wired (sendPrompt routed to worker)" },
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

  // Gate 3: /format command is in the worker's command list. The extension
  // host loads OPFS bundles asynchronously after session_switched, so
  // isWorkerReady() can be true before /format is registered. We must wait
  // for it to appear before submitting, otherwise routeSlashCommand falls
  // through to "Unknown command: /format".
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
          } catch (e) { return '[]'; }
        })()`,
      )) as string;
      try {
        const names = JSON.parse(json) as string[];
        return names.includes("/format") ? true : undefined;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 60_000, pollMs: 500, label: "/format registered in worker commands" },
  );
}

// ---------------------------------------------------------------------------
// Inline page scripts
// ---------------------------------------------------------------------------

/**
 * Locate the chat composer textarea by its placeholder (prefix match).
 */
const FIND_EDITOR_SNIPPET = `
  const editor = await (async () => {
    const findDeadline = Date.now() + 10000;
    while (Date.now() < findDeadline) {
      const found = [...document.querySelectorAll('textarea')]
        .find(t => (t.placeholder || '').startsWith('Type a message'));
      if (found) return found;
      await new Promise(r => setTimeout(r, 200));
    }
    throw new Error('chat editor (textarea[placeholder^="Type a message"]) not found after 10s');
  })();
`.trim();

/**
 * Submit a slash command through the Chat editor by setting the textarea
 * value via React's native setter, dispatching the input event, dismissing
 * any open dropdown, and dispatching an Enter keydown.
 */
const SUBMIT_SLASH_COMMAND = (command: string): string => `
(async () => {
  ${FIND_EDITOR_SNIPPET}
  const setter = Object.getOwnPropertyDescriptor(
    window.HTMLTextAreaElement.prototype, 'value'
  )?.set;
  if (!setter) throw new Error('HTMLTextAreaElement value setter unavailable');

  setter.call(editor, ${JSON.stringify(command)});
  editor.dispatchEvent(new Event('input', { bubbles: true }));

  // Dismiss the slash dropdown before submitting.
  editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
  await new Promise(r => setTimeout(r, 100));

  // Fire Enter as a keydown on the textarea — Editor.tsx submits on Enter.
  editor.dispatchEvent(new KeyboardEvent('keydown', {
    key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true,
  }));
  return 'submitted';
})()
`.trim();

/**
 * Wait for "1,234" to appear anywhere in the document body (formatting surface rendered).
 */
const WAIT_FOR_FORMATTED_NUMBER = `
(async () => {
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    if (document.body.innerText.includes('1,234')) return 'found';
    await new Promise(r => setTimeout(r, 300));
  }
  throw new Error('"1,234" not found after 15s. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Snapshot getAllSurfaceMessages() count immediately (no polling).
 * Returns the count as a number.
 */
const SNAPSHOT_SURFACE_MESSAGE_COUNT = `
(window.__pidroidTest?.getAllSurfaceMessages?.() ?? []).length
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui Phase 5 formatting + openUrl (Android)", () => {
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
  // Formatting surface must render with "1,234" after /format command.
  it(
    "formatting surface renders with '1,234' formatted number",
    async () => {
      cdpPort = await bootApp();
      await waitForTestSeam(cdpPort);

      // Check for uncaught errors during boot before proceeding.
      const log = await dumpLogcat();
      const uncaught = log
        .split("\n")
        .filter((l) => /E Tauri\/Console.*Uncaught/.test(l))
        .filter((l) => !l.includes("WebSocket connection"))
        .join("\n");
      expect(uncaught, `Worker uncaught errors during boot:\n${uncaught}`).toBe("");
      expect(log.includes(AGENT_WORKER_BOOT_MARKER), "worker boot marker missing").toBe(true);

      // Submit /format command.
      const submitResult = (await evaluateInTarget(
        cdpPort,
        "page",
        SUBMIT_SLASH_COMMAND("/format"),
      )) as string;
      expect(submitResult).toBe("submitted");

      // Wait for "1,234" to appear — confirms the formatting surface rendered
      // with the formatNumber expression evaluated correctly.
      const found = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_FORMATTED_NUMBER,
      )) as string;
      expect(found, '"1,234" should appear in the DOM after /format').toBe("found");
    },
    120_000,
  );

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // "Open A2UI Docs" button is visible and clickable — no crash, no new surface ops.
  //
  // Clicks the openUrl button and confirms no new S→C surface ops are emitted.
  // window.open assertion SKIPPED — window.open in Android WebView may open an
  // Intent rather than a new tab and is not reliably spy-able via CDP.
  // The SC2 Playwright test is the authoritative window.open check.
  it(
    "'Open A2UI Docs' button is visible and clickable (no crash; no new surface ops)",
    async () => {
      // cdpPort was set in Test 1 (same app boot, formatting surface is already visible).

      // Snapshot the current surface message count.
      const opsBefore = (await evaluateInTarget(
        cdpPort,
        "page",
        SNAPSHOT_SURFACE_MESSAGE_COUNT,
      )) as number;

      // Override window.open BEFORE clicking so it records the call instead of
      // navigating. openUrl is handled locally by the renderer as
      // window.open(url, '_blank'); in the Android WebView (no onCreateWindow
      // handler) that would otherwise navigate the current page to the external
      // URL — which hangs the CDP page target when the docs host is
      // unreachable (e.g. offline), timing this test out. Stubbing window.open
      // keeps the test hermetic (no internet required) and lets us assert the
      // exact URL, matching the authoritative Playwright SC2 spec.
      const clickResult = (await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          window.__openUrlCalls = [];
          window.open = (url) => { window.__openUrlCalls.push(String(url ?? '')); return null; };
          const deadline = Date.now() + 10000;
          while (Date.now() < deadline) {
            const btn = Array.from(document.querySelectorAll('button'))
              .find(b => b.textContent?.includes('Open A2UI Docs'));
            if (btn) {
              btn.click();
              return 'clicked';
            }
            await new Promise(r => setTimeout(r, 200));
          }
          throw new Error('"Open A2UI Docs" button not found after 10s. Body: ' + document.body.innerText.slice(0, 500));
        })()`,
      )) as string;
      expect(clickResult).toBe("clicked");

      // Wait 800ms for any async op to propagate (same budget as e2e spec).
      await new Promise((r) => setTimeout(r, 800));

      // (a) window.open must have been called with the docs URL — proves the
      //     openUrl action executed locally in the renderer.
      const openCalls = (await evaluateInTarget(
        cdpPort,
        "page",
        "window.__openUrlCalls ?? []",
      )) as string[];
      expect(openCalls, "openUrl should call window.open with the docs URL").toContain(
        "https://a2ui.org",
      );

      // (b) No new surface ops were emitted — openUrl is renderer-local and must
      //     not trigger any S→C surface operation from the worker. window.open
      //     is stubbed above, so the page stays intact and __pidroidTest remains
      //     defined; opsAfter must equal opsBefore.
      const opsAfter = (await evaluateInTarget(
        cdpPort,
        "page",
        SNAPSHOT_SURFACE_MESSAGE_COUNT,
      )) as number;
      expect(opsAfter, "no new surface ops after clicking openUrl button").toBe(opsBefore);
    },
    30_000,
  );
});
