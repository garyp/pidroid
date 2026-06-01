/**
 * Android emulator verification for the A2UI Phase 2 display catalog.
 *
 * Mirror of tests/e2e/a2ui-phase2.spec.ts for the real Android WebView.
 * Exercises the /progress extension command introduced in Phase 2 and verifies:
 *
 *   1. ProgressBar renders on Android (role="progressbar" element visible).
 *   2. The surface_op/surface_action channel carries updateDataModel ops that
 *      advance the bar to 100% (aria-valuenow=100 after the widget loop).
 *   3. Icon renders as a <span class="material-symbols-outlined"> with a
 *      non-zero bounding box, confirming the full Card › Column › Row tree.
 *
 * Surface rendering on Android has failed before (CSP blocking @a2ui/react,
 * structured-clone issues with A2uiWireMessage crossing the worker<->main
 * MessagePort via the Wry proxy, or updateDataModel ops being dropped because
 * worker-tauri-host didn't forward them). Unit tests and Playwright are not
 * sufficient — only the real Android WebView exercises JSPI, the Wry-proxy
 * MessagePort, and Chrome-flavour CSP.
 *
 * Lifecycle: force-stop + clear data per run (same pattern as a2ui-checklist.spec.ts).
 * SYSTEM_ALERT_WINDOW is denied so App.tsx falls back to the in-process worker,
 * which has full Pi RPC support. No LLM call is made — /progress is handled
 * entirely by the extension handler.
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
 * RPC support, including surface_op events). Returns the CDP port once the
 * worker boot marker is confirmed.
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
  // are initialised — including sample-progress). 90s timeout accommodates the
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
 * AND the /progress command has been registered in the worker's extension runtime.
 *
 * Gates:
 *   1. sendPrompt is available (PiRpcClient wired up).
 *   2. isWorkerReady() — session_switched received.
 *   3. /progress appears in __pidroidTest.getCommands() — confirms the extension
 *      finished loading and ChatView's get_commands result reflects it.
 *
 * Without gate 3 the slash router fires before the command is in
 * slashCommandInfos, producing "Unknown command: /progress".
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

  // Gate 3: /progress command is in the worker's command list. The extension
  // host loads OPFS bundles asynchronously after session_switched, so
  // isWorkerReady() can be true before /progress is registered. We must wait
  // for it to appear before submitting, otherwise routeSlashCommand falls
  // through to "Unknown command: /progress".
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
        return names.includes("/progress") ? true : undefined;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "/progress registered in worker commands" },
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
 * Type "/" into the composer and wait for the slash-command dropdown to list
 * `progress`. Clears the editor afterwards so the subsequent SUBMIT_SLASH_COMMAND
 * starts from an empty input.
 */
const WAIT_FOR_PROGRESS_IN_DROPDOWN = `
(async () => {
  ${FIND_EDITOR_SNIPPET}
  const setter = Object.getOwnPropertyDescriptor(
    window.HTMLTextAreaElement.prototype, 'value'
  )?.set;
  if (!setter) throw new Error('HTMLTextAreaElement value setter unavailable');

  // Type "/" to open the slash dropdown.
  setter.call(editor, '/');
  editor.dispatchEvent(new Event('input', { bubbles: true }));

  const dropdownDeadline = Date.now() + 15000;
  while (Date.now() < dropdownDeadline) {
    const names = [...document.querySelectorAll('.slash-dropdown-name')]
      .map(n => n.textContent || '');
    if (names.some(n => n.includes('progress'))) {
      // Clear the editor and dismiss the dropdown before returning.
      setter.call(editor, '');
      editor.dispatchEvent(new Event('input', { bubbles: true }));
      editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      return 'found';
    }
    await new Promise(r => setTimeout(r, 250));
  }
  throw new Error('"progress" never appeared in .slash-dropdown-name after 15s');
})()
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
 * Wait for specific text to appear in the DOM (polls every 200ms).
 * Returns 'found' or throws on timeout.
 */
const WAIT_FOR_ARIA_ROLE = (role: string, timeoutMs = 15_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const el = document.querySelector('[role="${role}"]');
    if (el) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Element with role="${role}" not found after ${timeoutMs}ms. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Wait for aria-valuenow to reach the target value on a progressbar element.
 * The /progress widget loop runs for ~3s (11 steps × 300ms); we allow 15s total.
 */
const WAIT_FOR_PROGRESSBAR_VALUE = (target: number, timeoutMs = 15_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const el = document.querySelector('[role="progressbar"]');
    if (el) {
      const v = Number(el.getAttribute('aria-valuenow'));
      if (v === ${target}) return 'reached';
    }
    await new Promise(r => setTimeout(r, 300));
  }
  const el = document.querySelector('[role="progressbar"]');
  const current = el ? el.getAttribute('aria-valuenow') : 'no-element';
  throw new Error('progressbar aria-valuenow never reached ${target} (current: ' + current + ') after ${timeoutMs}ms');
})()
`.trim();

/**
 * Get bounding box info for the first material-symbols-outlined span.
 * Returns JSON { width, height } or throws if the span is not found.
 */
const GET_ICON_BOUNDING_BOX = `
(async () => {
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    const span = document.querySelector('span.material-symbols-outlined');
    if (span) {
      const box = span.getBoundingClientRect();
      return JSON.stringify({ width: box.width, height: box.height });
    }
    await new Promise(r => setTimeout(r, 300));
  }
  throw new Error('span.material-symbols-outlined not found after 15s. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui Phase 2 display catalog (Android)", () => {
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
  // A green boot without uncaught errors is the baseline for the surface tests.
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
  // Submit /progress and verify the ProgressBar renders and advances to 100%.
  //
  // Exercises the full Phase 2 path on Android:
  //   - routeSlashCommand → sampleProgressFactory handler (in worker)
  //   - ProgressWidget.render → Surface.create → surface_op events emitted
  //   - surface_op crossing worker<->main MessagePort (Wry proxy)
  //   - SurfaceStore buffering the createSurface + updateComponents messages
  //   - A2uiSurfaceContainer rendering via MessageProcessor + pidroidCatalog
  //   - ProgressWidget.advance() → updateDataModel ops driving aria-valuenow to 100
  //
  // If updateDataModel ops are dropped (structured-clone failure or proxy gap),
  // aria-valuenow stays at 0 and the assertion fails with a clear diagnostic.
  it(
    "/progress renders ProgressBar and advances to 100% via updateDataModel",
    async () => {
      // cdpPort was set in Test 1 (same app boot).
      // Wait for the slash-command dropdown to list `progress` — proves
      // ChatView's get_commands fetch has settled with the extension command.
      const dropdownReady = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_PROGRESS_IN_DROPDOWN,
      )) as string;
      expect(dropdownReady).toBe("found");

      const submitResult = (await evaluateInTarget(
        cdpPort,
        "page",
        SUBMIT_SLASH_COMMAND("/progress"),
      )) as string;
      expect(submitResult).toBe("submitted");

      // Wait for the progressbar ARIA element to appear. If surface_op events
      // are dropped (CSP, structured-clone, or proxy gap), the element never
      // appears and we get a descriptive error.
      const progressbarFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_ARIA_ROLE("progressbar", 15_000),
      )) as string;
      expect(progressbarFound, "progressbar ARIA element should appear in the DOM").toBe("found");

      // Wait for the progress bar to complete its 0→100% advance loop (~3s).
      // Uses a longer timeout (15s) to account for Android being slower than
      // the Playwright stack.
      const reachedResult = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_PROGRESSBAR_VALUE(100, 15_000),
      )) as string;
      expect(reachedResult, "progressbar aria-valuenow should reach 100").toBe("reached");

      // Diagnostic: dump surface-related logcat on failure.
      const log = await dumpLogcat();
      const surfaceLines = log
        .split("\n")
        .filter((l) => l.includes("[a2ui]") || l.includes("surface_op") || l.includes("A2uiSurface"))
        .join("\n");
      if (surfaceLines) {
        console.log("[a2ui-phase2.spec] surface-related logcat:\n", surfaceLines);
      }
    },
    60_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // Verify the Icon renders inside the progress surface.
  //
  // The ProgressWidget emits Icon({ name: "hourglass_empty" }) in its header.
  // basicCatalog renders this as <span class="material-symbols-outlined">.
  // On Android this can fail if the CSP blocks the font or the span is
  // collapsed to zero dimensions — we assert a non-zero bounding box.
  //
  // Relies on the progressbar being visible from Test 2 (same app boot/session).
  it(
    "Icon renders inside the progress surface with non-zero bounding box",
    async () => {
      // The progressbar is already visible from Test 2; no re-submit needed.
      // Poll for the icon span directly.
      const boxJson = (await evaluateInTarget(
        cdpPort,
        "page",
        GET_ICON_BOUNDING_BOX,
      )) as string;

      let box: { width: number; height: number };
      try {
        box = JSON.parse(boxJson) as { width: number; height: number };
      } catch {
        throw new Error(`GET_ICON_BOUNDING_BOX returned non-JSON: ${boxJson}`);
      }

      expect(box.width, "Icon span width should be greater than 0").toBeGreaterThan(0);
      expect(box.height, "Icon span height should be greater than 0").toBeGreaterThan(0);
    },
    30_000,
  );
});
