/**
 * Android emulator verification for the A2UI Phase 4 client-side validation.
 *
 * Mirror of tests/e2e/a2ui-phase4.spec.ts for the real Android WebView.
 * Exercises the /form extension command and verifies that Checkable.checks
 * validation works correctly on Android:
 *
 *   1. Form surface renders on Android WebView (regression — same as Phase 3).
 *   2. Empty name blocks submit (SC2, Android): Submit is disabled, force-clicking
 *      does not fire the action, no deleteSurface op is emitted.
 *   3. Filled name submits (SC7 regression, Android): filling the name and
 *      clicking Submit still causes the form to disappear and a deleteSurface op.
 *
 * Phase 4 adds onError subscriptions and validation logic inside the agent worker
 * (src/agent/widgets/surface-runtime.ts). Per AGENTS.md, any change to
 * src/agent/** mandates Android emulator verification — unit tests and Playwright
 * are not sufficient because JSPI, structured-clone across the Wry MessagePort,
 * and Chrome-flavour CSP may reject code paths that pass in Node/JSDOM.
 *
 * Lifecycle: force-stop + clear data per test run (same pattern as Phase 3).
 * SYSTEM_ALERT_WINDOW is denied so App.tsx uses the in-process worker path,
 * which has full Pi RPC support (surface_op events, surface_action commands).
 * No LLM call is made — /form is handled entirely by the extension handler.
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
// Boot helpers (verbatim from a2ui-phase3.spec.ts)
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
    // 60s: Phase 4 runs after Phase 3 has exercised the emulator; give the
    // extension loader extra headroom in case OPFS I/O is slower on warm boot.
    { timeoutMs: 60_000, pollMs: 500, label: "/form registered in worker commands" },
  );
}

// ---------------------------------------------------------------------------
// Inline page scripts (verbatim from a2ui-phase3.spec.ts)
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
  el.focus();
  setter.call(el, ${JSON.stringify(value)});
  el.dispatchEvent(new Event('input', { bubbles: true }));
  await new Promise(r => setTimeout(r, 100));
  // React maps onBlur to native focusout events, so a synthetic
  // new Event('blur') never triggers the autoCommit handler (nightly run
  // #69: 40 submit retries all rejected because $autoCommit never reached
  // the worker). el.blur() on the focused element fires real blur+focusout;
  // the explicit focusout dispatch is a fallback in case focus() was a no-op
  // (e.g. the WebView window not focused). A duplicate focusout is harmless —
  // autoCommit re-sends the same value.
  el.blur();
  el.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
  return 'done';
})()
`.trim();

/**
 * Click the Submit button. Force-clicks it so the test works whether or not
 * the button is rendered as disabled (the spec checks separately that the
 * action did NOT fire after a force-click on the disabled button).
 * Returns 'clicked' on success.
 */
const FORCE_CLICK_SUBMIT_BUTTON = `
(async () => {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const btns = [...document.querySelectorAll('button')];
    const submit = btns.find(b => (b.textContent || '').trim() === 'Submit');
    if (submit) {
      // Dispatch a synthetic click that bypasses the disabled attribute.
      submit.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
      return 'clicked';
    }
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Submit button not found after 10s. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

/**
 * Repeatedly click the enabled Submit button until the form's text input
 * disappears (surface deleted). Returns 'gone' on success.
 *
 * Why a retry loop instead of one click: the button's disabled state is
 * computed CLIENT-side from the local data model, but the submit action is
 * validated WORKER-side (surface-runtime.ts) against the worker's copy of
 * the model, which only updates when the blur-triggered $autoCommit action
 * arrives. A single click can overtake the $autoCommit in flight, get
 * rejected as VALIDATION_FAILED, and nothing retries — the form then stays
 * forever (nightly runs #67/#68 failed exactly this way; a fixed 500 ms
 * pre-click sleep was the first, insufficient fix). Re-clicking until the
 * surface deletes makes the eventual consistency explicit; once the worker
 * has the committed name the submit passes validation and deletes the form.
 */
const SUBMIT_UNTIL_DELETED = `
(async () => {
  const deadline = Date.now() + 30000;
  let clicks = 0;
  let lastDisabled = 'button not found';
  while (Date.now() < deadline) {
    // Surface deletion is a SOFT delete: the form stays in the DOM behind a
    // non-interactive shield (same assertion a2ui-phase3's submit test uses).
    // Waiting for input[type="text"] to leave the DOM — as this test did
    // until nightly run #71 — can never succeed; its diagnostics showed 59
    // successful clicks on an enabled button with the form "still present".
    if (document.querySelector('.surface-deleted-shield')) return 'deleted';
    const input = document.querySelector('input[type="text"]');
    if (!input) return 'deleted';
    // Re-fire focusout each round in case an earlier autoCommit was lost.
    input.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
    const btns = [...document.querySelectorAll('button')];
    const submit = btns.find(b => (b.textContent || '').trim() === 'Submit');
    if (submit) {
      lastDisabled = String(submit.disabled);
      if (!submit.disabled) {
        submit.click();
        clicks++;
      }
    }
    await new Promise(r => setTimeout(r, 500));
  }
  const input = document.querySelector('input[type="text"]');
  const ops = JSON.stringify(window.__pidroidTest?.getAllSurfaceMessages?.() ?? []).slice(0, 800);
  throw new Error(
    'no soft-delete shield after 30s. clicks=' + clicks +
    ' lastDisabled=' + lastDisabled +
    ' inputValue=' + JSON.stringify(input ? input.value : null) +
    ' surfaceOps=' + ops
  );
})()
`.trim();

/**
 * Check whether the Submit button is disabled.
 * Returns true if disabled, false otherwise.
 */
const IS_SUBMIT_DISABLED = `
(async () => {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const btns = [...document.querySelectorAll('button')];
    const submit = btns.find(b => (b.textContent || '').trim() === 'Submit');
    if (submit) return submit.disabled;
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Submit button not found after 10s');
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

/**
 * Snapshot getAllSurfaceMessages() immediately (no polling).
 * Returns the JSON-serialised message array.
 */
const SNAPSHOT_SURFACE_MESSAGES = `
JSON.stringify(window.__pidroidTest?.getAllSurfaceMessages?.() ?? [])
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui Phase 4 validation (Android)", () => {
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
  // Regression: form surface must still render on Android after Phase 4
  // changes (onError hook wiring, validation logic in surface-runtime.ts).
  it(
    "form surface renders on Android WebView (regression)",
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
      expect(inputFound, 'input[type="text"] should appear in the DOM after /form').toBe("found");

      // Diagnostic: dump surface-related logcat on failure.
      const logAfter = await dumpLogcat();
      const surfaceLines = logAfter
        .split("\n")
        .filter((l) => l.includes("[a2ui]") || l.includes("surface_op") || l.includes("A2uiSurface"))
        .join("\n");
      if (surfaceLines) {
        console.log("[a2ui-phase4.spec] surface-related logcat:\n", surfaceLines);
      }
    },
    120_000,
  );

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // SC2 (Phase 4) — empty name blocks submit on Android.
  //
  // With the Name field empty the Button's checks evaluate to invalid and the
  // button is rendered as disabled. A force-click must not fire the action —
  // no deleteSurface op must appear in the surface message log, and the form
  // input must remain visible.
  //
  // This verifies that the VALIDATION_FAILED path in surface-runtime.ts works
  // through the real Wry MessagePort bridge on Android (JSPI + Chrome CSP).
  it(
    "empty name blocks submit on Android — no deleteSurface op (SC2, Android)",
    async () => {
      // cdpPort was set in Test 1 (same app boot, form is already visible).

      // Confirm the Submit button is disabled (Phase 4 validation working).
      const isDisabled = (await evaluateInTarget(
        cdpPort,
        "page",
        IS_SUBMIT_DISABLED,
      )) as boolean;
      expect(isDisabled, "Submit button should be disabled when name is empty").toBe(true);

      // Force-click the disabled button — the action must NOT fire.
      const clickResult = (await evaluateInTarget(
        cdpPort,
        "page",
        FORCE_CLICK_SUBMIT_BUTTON,
      )) as string;
      expect(clickResult).toBe("clicked");

      // Wait 800ms for any async op to propagate (same budget as e2e spec).
      await new Promise((r) => setTimeout(r, 800));

      // Form input must still be visible — surface.delete() was not called.
      const stillVisible = (await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          // Short poll: if the element disappeared in the 800ms window that's a failure.
          const el = document.querySelector('input[type="text"]');
          return el ? 'visible' : 'gone';
        })()`,
      )) as string;
      expect(stillVisible, 'form input[type="text"] must remain visible after blocked submit').toBe(
        "visible",
      );

      // No deleteSurface op must appear in the surface message log.
      const msgsJson = (await evaluateInTarget(
        cdpPort,
        "page",
        SNAPSHOT_SURFACE_MESSAGES,
      )) as string;
      const msgs = JSON.parse(msgsJson) as Array<Record<string, unknown>>;
      const hasDelete = msgs.some((op) => !!op.deleteSurface);
      expect(hasDelete, "deleteSurface must NOT appear after empty-name submit").toBe(false);
    },
    30_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // SC7 regression — filled name still submits on Android.
  //
  // Fills the Name field with "Android", blurs it to trigger autoCommit,
  // then clicks Submit. The form must disappear and a deleteSurface op must
  // arrive — confirming that validation passes when the field is non-empty
  // and the Phase 4 changes did not break the Phase 3 happy path.
  it(
    "filled name submits on Android (SC7 regression)",
    async () => {
      // cdpPort was set in Test 1 (same app boot, form is still visible from Test 2).

      // Fill the name field and blur to trigger autoCommit.
      const fillResult = (await evaluateInTarget(
        cdpPort,
        "page",
        FILL_AND_BLUR_TEXT_INPUT("Android"),
      )) as string;
      expect(fillResult).toBe("done");

      // Click Submit (retrying while the form persists) until the surface is
      // soft-deleted (shield appears) — see SUBMIT_UNTIL_DELETED.
      const deleted = (await evaluateInTarget(
        cdpPort,
        "page",
        SUBMIT_UNTIL_DELETED,
      )) as string;
      expect(deleted, "surface should be soft-deleted after successful submit").toBe("deleted");

      // Confirm deleteSurface op arrived in the surface message log.
      const deleteFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_DELETE_SURFACE,
      )) as string;
      expect(deleteFound, "deleteSurface op should appear in getAllSurfaceMessages").toBe("found");
    },
    // SUBMIT_UNTIL_DELETED alone can run 30 s before reporting.
    90_000,
  );
});
