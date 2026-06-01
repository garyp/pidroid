/**
 * Android emulator verification for the A2UI surface op/action channel.
 *
 * Exercises the full surface_op event + surface_action command round-trip
 * across the real worker<->main MessagePort on an Android WebView, where
 * structured-clone behaviour and CSP differ from the Node/Playwright stack.
 *
 * Specifically verifies:
 *   1. The /checklist extension command fires on slash-command dispatch.
 *   2. surface_op events produced by ChecklistWidget travel from the worker
 *      through worker-tauri-proxy → worker-tauri-host → SurfaceStore.
 *   3. A2uiSurfaceContainer folds the ops through MessageProcessor and the
 *      pidroidCatalog renders the items in the DOM.
 *   4. Tapping a row fires a surface_action Pi RPC command (client → worker),
 *      ChecklistWidget.onAction() toggles the item, and updateDataModel arrives
 *      back on the main thread so the DOM reflects the change.
 *
 * Surface rendering on Android has failed before (CSP blocking @a2ui/react or
 * @a2ui/web_core, structured-clone issues with A2uiWireMessage crossing the
 * MessagePort, or worker-tauri-host not forwarding surface_op events). Unit
 * tests and Playwright are not sufficient — only the real Android WebView
 * exercises JSPI, the Wry-proxy MessagePort, and the Chrome-flavour CSP.
 *
 * Lifecycle: force-stop + clear data per run (same as all other Android specs).
 * SYSTEM_ALERT_WINDOW is denied so App.tsx falls back to the in-process worker,
 * which has full Pi RPC support. The mock LLM (PIDROID_MOCK_LLM=1, set globally
 * in tests/android/global-setup.ts) is NOT needed here — /checklist is handled
 * entirely by the extension handler; no LLM call is made.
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
  // are initialised — including sample-checklist). 90s timeout accommodates the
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
 * AND the /checklist command has been registered in the worker's extension runtime.
 *
 * Gates:
 *   1. sendPrompt is available (PiRpcClient wired up).
 *   2. isWorkerReady() — session_switched received.
 *   3. /checklist appears in __pidroidTest.getCommands() — confirms the extension
 *      finished loading and ChatView's get_commands result reflects it.
 *
 * Without gate 3 the slash router fires before the command is in
 * slashCommandInfos, producing "Unknown command: /checklist".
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

  // Gate 3: /checklist command is in the worker's command list. The extension
  // host loads OPFS bundles asynchronously after session_switched, so
  // isWorkerReady() can be true before /checklist is registered. We must wait
  // for it to appear before submitting, otherwise routeSlashCommand falls
  // through to "Unknown command: /checklist".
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
        return names.includes("/checklist") ? true : undefined;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "/checklist registered in worker commands" },
  );
}

// ---------------------------------------------------------------------------
// Inline page scripts
// ---------------------------------------------------------------------------

/**
 * Locate the chat composer textarea by its placeholder (prefix match — the
 * actual placeholder is "Type a message (Enter to send, Shift+Enter for newline)").
 *
 * Defined as an IIFE so the helper has its own scope and doesn't shadow
 * `deadline` (or `editor`) when interpolated alongside other inline scripts.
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
 * `checklist`. Mirrors the Playwright e2e gate. Returns when the command name
 * is visible in the dropdown (proves ChatView has refreshed its slash list to
 * include the extension-registered command). Clears the editor afterwards so
 * the subsequent SUBMIT_SLASH_COMMAND starts from an empty input.
 */
const WAIT_FOR_CHECKLIST_IN_DROPDOWN = `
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
    if (names.some(n => n.includes('checklist'))) {
      // Clear the editor and dismiss the dropdown before returning.
      setter.call(editor, '');
      editor.dispatchEvent(new Event('input', { bubbles: true }));
      editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      return 'found';
    }
    await new Promise(r => setTimeout(r, 250));
  }
  throw new Error('"checklist" never appeared in .slash-dropdown-name after 15s');
})()
`.trim();

/**
 * Submit a slash command through the Chat editor by setting the textarea
 * value via React's native setter, dispatching the input event, dismissing
 * any open dropdown, and dispatching an Enter keydown. Exercises the full
 * Editor.submit → onSend → ChatView.handleSubmit → routeSlashCommand path.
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

  // Fire Enter as a keydown on the textarea — Editor.tsx submits on Enter
  // (and Shift+Enter for newline), matching the production handler.
  editor.dispatchEvent(new KeyboardEvent('keydown', {
    key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true,
  }));
  return 'submitted';
})()
`.trim();

/**
 * Wait for specific text to appear in the DOM (polls every 200ms).
 * Returns the found text or throws on timeout.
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
 * Find the A2UI Button (rendered by pidroidCatalog) whose inner text includes
 * \`label\`, tap it via .click(), and return 'clicked'. Throws if no such
 * button is found.
 *
 * The ChecklistWidget renders each row as a Button containing a Row of two
 * Text components ([mark] [label]). To trigger the A2UI action handler we must
 * click the actual <button> element — clicking a child Text span would just
 * bubble a normal DOM click that the surface action handler ignores.
 */
const CLICK_BUTTON_WITH_TEXT = (label: string): string => `
(async () => {
  const buttons = [...document.querySelectorAll('button')];
  const match = buttons.find(el => (el.innerText || '').includes(${JSON.stringify(label)}));
  if (!match) {
    throw new Error('No <button> with text ' + ${JSON.stringify(label)} + ' found. DOM: ' + document.body.innerText.slice(0, 500));
  }
  match.click();
  return 'clicked';
})()
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui surface op/action channel (Android)", () => {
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
  // Submit /checklist and verify surface renders items in the DOM.
  //
  // Exercises:
  //   - routeSlashCommand → extensionRunner.executeCommand (in worker)
  //   - ChecklistWidget.render → Surface.create → surface_op events emitted
  //   - surface_op crossing the worker<->main MessagePort (Wry proxy)
  //   - SurfaceStore buffering the messages
  //   - A2uiSurfaceContainer rendering via MessageProcessor + pidroidCatalog
  //
  // If surface_op events are dropped (CSP, structured-clone, or proxy gap),
  // the DOM will have no checklist items and the assertion fails with a
  // useful body-text diagnostic.
  it(
    "/checklist milk, eggs renders items via A2UI surface",
    async () => {
      // cdpPort was set in Test 1 (same app boot).
      // Wait for the slash-command dropdown to list `checklist` — proves
      // ChatView's get_commands fetch has settled with the extension command.
      // Without this gate the submit races against extension load and falls
      // through to "Unknown command: /checklist".
      const dropdownReady = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_CHECKLIST_IN_DROPDOWN,
      )) as string;
      expect(dropdownReady).toBe("found");

      const submitResult = (await evaluateInTarget(
        cdpPort,
        "page",
        SUBMIT_SLASH_COMMAND("/checklist milk, eggs"),
      )) as string;
      expect(submitResult).toBe("submitted");

      // Wait for the "milk" item to appear in the DOM. The surface must have
      // rendered via A2uiSurfaceContainer + pidroidCatalog for this to pass.
      const foundResult = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("milk", 15_000),
      )) as string;
      expect(foundResult, '"milk" should be visible in the A2UI surface').toBe("found");

      // "eggs" must also be present.
      const eggsFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("eggs", 5_000),
      )) as string;
      expect(eggsFound, '"eggs" should be visible in the A2UI surface').toBe("found");

      // Diagnostic: dump logcat surface-related lines on failure to aid debugging.
      const log = await dumpLogcat();
      const surfaceLines = log
        .split("\n")
        .filter((l) => l.includes("[a2ui]") || l.includes("surface_op") || l.includes("A2uiSurface"))
        .join("\n");
      if (surfaceLines) {
        console.log("[a2ui-checklist.spec] surface-related logcat:\n", surfaceLines);
      }
    },
    60_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // Tap the "milk" item and verify the toggle round-trip.
  //
  // Exercises:
  //   - User click → A2uiSurface fires action → client.sendSurfaceAction
  //   - surface_action Pi RPC command crossing main→worker MessagePort
  //   - ChecklistWidget.onAction → surface.setData → updateDataModel emitted
  //   - updateDataModel crossing worker→main MessagePort
  //   - SurfaceStore notifying → A2uiSurfaceContainer re-renders
  //   - DOM update visible as toggled mark text
  //
  // This is the critical path that distinguishes "rendering works" (Test 2)
  // from "the full interactive channel is alive" (Test 3).
  it(
    "tapping a checklist item fires surface_action and toggles the item",
    async () => {
      // Click the "milk" Button — if the surface is correctly rendered as
      // interactive pidroidCatalog Button components, click() fires the A2UI
      // action which routes to surface_action over Pi RPC.
      const clickResult = (await evaluateInTarget(
        cdpPort,
        "page",
        CLICK_BUTTON_WITH_TEXT("milk"),
      )) as string;
      expect(clickResult).toBe("clicked");

      // After the surface_action → updateDataModel → re-render cycle, the item
      // should appear toggled. ChecklistWidget uses "[x]" for done items.
      // We poll for either the "[x]" mark or the item text remaining visible
      // (the item persists even after toggle — only the mark changes).
      //
      // Wait for "[x]" to appear in the DOM (toggle confirmation).
      const toggledResult = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("[x]", 8_000),
      )) as string;
      expect(toggledResult, '"[x]" mark should appear after toggle via surface_action').toBe("found");

      // "eggs" must remain visible (other items unaffected).
      const eggsStillFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("eggs", 3_000),
      )) as string;
      expect(eggsStillFound, '"eggs" should still be visible after toggling milk').toBe("found");

      // Diagnostic: surface lines from logcat.
      const log = await dumpLogcat();
      const actionLines = log
        .split("\n")
        .filter(
          (l) =>
            l.includes("[a2ui]") ||
            l.includes("surface_action") ||
            l.includes("updateDataModel") ||
            l.includes("toggle"),
        )
        .join("\n");
      if (actionLines) {
        console.log("[a2ui-checklist.spec] action-related logcat:\n", actionLines);
      }
    },
    30_000,
  );
});
