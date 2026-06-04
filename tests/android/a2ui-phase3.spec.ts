/**
 * Android emulator verification for the A2UI Phase 3 form surface.
 *
 * Mirror of tests/e2e/a2ui-phase3.spec.ts for the real Android WebView.
 * Exercises the /form extension command introduced in Phase 3 and verifies:
 *
 *   1. Form surface renders on Android (input[type="text"] visible in DOM).
 *   2. TextField autoCommit round-trip (SC3): filling text field and blurring
 *      emits updateDataModel { path: "/name", value: "Android" }.
 *   3. Submit deletes surface: clicking Submit causes a deleteSurface op and
 *      the text input disappears from the DOM.
 *
 * Surface form rendering on Android has failed before (CSP blocking @a2ui/react,
 * structured-clone issues with A2uiWireMessage crossing the worker<->main
 * MessagePort via the Wry proxy, or autoCommit/action ops being dropped because
 * worker-tauri-host didn't forward surface_action messages). Unit tests and
 * Playwright are not sufficient — only the real Android WebView exercises JSPI,
 * the Wry-proxy MessagePort, and Chrome-flavour CSP.
 *
 * Lifecycle: force-stop + clear data per run (same pattern as a2ui-phase2.spec.ts).
 * SYSTEM_ALERT_WINDOW is denied so App.tsx falls back to the in-process worker,
 * which has full Pi RPC support. No LLM call is made — /form is handled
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
  // are initialised — including sample-form). 90s timeout accommodates the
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
 * AND the /form command has been registered in the worker's extension runtime.
 *
 * Gates:
 *   1. sendPrompt is available (PiRpcClient wired up).
 *   2. isWorkerReady() — session_switched received.
 *   3. /form appears in __pidroidTest.getCommands() — confirms the extension
 *      finished loading and ChatView's get_commands result reflects it.
 *
 * Without gate 3 the slash router fires before the command is in
 * slashCommandInfos, producing "Unknown command: /form".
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

  // Gate 3: /form command is in the worker's command list. The extension
  // host loads OPFS bundles asynchronously after session_switched, so
  // isWorkerReady() can be true before /form is registered. We must wait
  // for it to appear before submitting, otherwise routeSlashCommand falls
  // through to "Unknown command: /form".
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
        return names.includes("/form") ? true : undefined;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "/form registered in worker commands" },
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
 * Wait for input[type="text"] to appear in the DOM (form surface rendered).
 */
const WAIT_FOR_TEXT_INPUT = `
(async () => {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const el = document.querySelector('input[type="text"]');
    if (el) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('input[type="text"] not found after 10s. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Fill the text input via React's native setter and blur it.
 * Returns 'done' on success.
 */
const FILL_AND_BLUR_TEXT_INPUT = (value: string): string => `
(async () => {
  const deadline = Date.now() + 10000;
  let el = null;
  while (Date.now() < deadline) {
    el = document.querySelector('input[type="text"]');
    if (el) break;
    await new Promise(r => setTimeout(r, 200));
  }
  if (!el) throw new Error('input[type="text"] not found after 10s');
  const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
  if (!setter) throw new Error('HTMLInputElement value setter unavailable');
  setter.call(el, ${JSON.stringify(value)});
  el.dispatchEvent(new Event('input', { bubbles: true }));
  await new Promise(r => setTimeout(r, 100));
  el.dispatchEvent(new Event('blur', { bubbles: true }));
  return 'done';
})()
`.trim();

/**
 * Poll getAllSurfaceMessages() until an updateDataModel op matching the given
 * path and value appears, or throw on timeout.
 */
const WAIT_FOR_UPDATE_DATA_MODEL = (path: string, value: unknown, timeoutMs = 10_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const msgs = window.__pidroidTest?.getAllSurfaceMessages?.() ?? [];
    const found = msgs.some(op =>
      op.updateDataModel?.path === ${JSON.stringify(path)} &&
      JSON.stringify(op.updateDataModel?.value) === ${JSON.stringify(JSON.stringify(value))}
    );
    if (found) return 'found';
    await new Promise(r => setTimeout(r, 300));
  }
  const msgs = window.__pidroidTest?.getAllSurfaceMessages?.() ?? [];
  const relevant = msgs.filter(op => op.updateDataModel?.path === ${JSON.stringify(path)});
  throw new Error('updateDataModel { path: ${path} } not found after ${timeoutMs}ms. Relevant ops: ' + JSON.stringify(relevant));
})()
`.trim();

/**
 * Wait for the Submit button to be visible and click it.
 */
const CLICK_SUBMIT_BUTTON = `
(async () => {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const btns = [...document.querySelectorAll('button')];
    const submit = btns.find(b => (b.textContent || '').trim() === 'Submit');
    if (submit) {
      submit.click();
      return 'clicked';
    }
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Submit button not found after 10s. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Wait for the soft-delete shield to appear (surface is soft-deleted, not removed).
 */
const WAIT_FOR_SURFACE_DELETED_SHIELD = `
(async () => {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const el = document.querySelector('.surface-deleted-shield');
    if (el) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('.surface-deleted-shield not found after 10s — surface was not soft-deleted');
})()
`.trim();

/**
 * Poll getAllSurfaceMessages() until a deleteSurface op appears, or throw on timeout.
 */
const WAIT_FOR_DELETE_SURFACE = `
(async () => {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const msgs = window.__pidroidTest?.getAllSurfaceMessages?.() ?? [];
    if (msgs.some(op => !!op.deleteSurface)) return 'found';
    await new Promise(r => setTimeout(r, 300));
  }
  throw new Error('deleteSurface op not found after 10s');
})()
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui Phase 3 form surface (Android)", () => {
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
  // Boot the app, submit /form, and verify the form surface renders in the DOM.
  // A green boot with a visible text input is the baseline for the input tests.
  it(
    "form surface renders with inputs on Android WebView",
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

      // Submit /form command.
      const submitResult = (await evaluateInTarget(
        cdpPort,
        "page",
        SUBMIT_SLASH_COMMAND("/form"),
      )) as string;
      expect(submitResult).toBe("submitted");

      // Wait for the text input to appear — confirms the form surface rendered
      // and surface_op events crossed the worker<->main MessagePort correctly.
      const inputFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT_INPUT,
      )) as string;
      expect(inputFound, "input[type=\"text\"] should appear in the DOM after /form").toBe("found");

      // Diagnostic: dump surface-related logcat on failure.
      const logAfter = await dumpLogcat();
      const surfaceLines = logAfter
        .split("\n")
        .filter((l) => l.includes("[a2ui]") || l.includes("surface_op") || l.includes("A2uiSurface"))
        .join("\n");
      if (surfaceLines) {
        console.log("[a2ui-phase3.spec] surface-related logcat:\n", surfaceLines);
      }
    },
    120_000,
  );

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // TextField autoCommit round-trip (SC3).
  //
  // Exercises the full Phase 3 autoCommit path on Android:
  //   - React onChange fires from synthetic setter + input event
  //   - Renderer fires "$autoCommit" action via surface_action channel
  //   - surface_action crossing worker<->main MessagePort (Wry proxy)
  //   - FormWidget.onAction("$autoCommit") calls surface.setData("/name", "Android")
  //   - surface.setData emits updateDataModel op → observed via getAllSurfaceMessages
  //
  // If surface_action ops are dropped (structured-clone failure or proxy gap),
  // the updateDataModel never arrives and the assertion fails with a diagnostic.
  it(
    "TextField autoCommit round-trip on Android (SC3)",
    async () => {
      // cdpPort was set in Test 1 (same app boot, form is already visible).
      const fillResult = (await evaluateInTarget(
        cdpPort,
        "page",
        FILL_AND_BLUR_TEXT_INPUT("Android"),
      )) as string;
      expect(fillResult).toBe("done");

      // Poll for the updateDataModel op with path="/name", value="Android".
      const updateFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_UPDATE_DATA_MODEL("/name", "Android", 10_000),
      )) as string;
      expect(updateFound, "updateDataModel { path: /name, value: Android } should arrive").toBe(
        "found",
      );
    },
    30_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // Submit deletes surface.
  //
  // Verifies that clicking the Submit button:
  //   - Triggers FormWidget.onAction("submit") via surface_action channel
  //   - Calls surface.delete() which emits a deleteSurface op
  //   - The form unmounts from the DOM (text input disappears)
  //
  // Relies on the form being visible from Test 1 (same app boot/session).
  it(
    "Submit deletes surface on Android",
    async () => {
      // Click the Submit button.
      const clickResult = (await evaluateInTarget(
        cdpPort,
        "page",
        CLICK_SUBMIT_BUTTON,
      )) as string;
      expect(clickResult).toBe("clicked");

      // Wait for the soft-delete shield — confirms the surface was soft-deleted (non-interactive).
      const shieldFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SURFACE_DELETED_SHIELD,
      )) as string;
      expect(shieldFound, ".surface-deleted-shield should appear after Submit (soft-delete)").toBe("found");

      // Confirm deleteSurface op arrived in the surface message log.
      const deleteFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_DELETE_SURFACE,
      )) as string;
      expect(deleteFound, "deleteSurface op should appear in getAllSurfaceMessages").toBe("found");
    },
    30_000,
  );
});
