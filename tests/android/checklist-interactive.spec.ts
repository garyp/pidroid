/**
 * Android emulator: end-to-end interactive checklist round-trip on a real
 * WebView. Verifies the cross-thread custom_entry_action wire works on
 * Chromium-Android (which has historically had structured-clone /
 * MessagePort quirks the unit suite can't catch).
 *
 * Flow:
 *   1. Boot the app clean (clearAppData + startApp).
 *   2. Wait for the agent worker boot marker.
 *   3. Wait for the /checklist slash command to appear in the slash dropdown.
 *   4. Type "/checklist a, b, c" into the editor and submit.
 *   5. Wait for .msg-checklist to appear.
 *   6. Programmatically click the middle checkbox (item 'b').
 *   7. Wait for a SECOND .msg-checklist to appear with item 'b' toggled.
 */

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  clearAppData,
  clearLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async function waitForWebView(): Promise<number> {
  await removeAllForwards();
  return waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 60_000, pollMs: 500, label: "WebView CDP socket" },
  );
}

async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView
  // overlay. This forces App.tsx to fall back to the in-process worker path.
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();

  const cdpPort = await waitForWebView();

  // Wait for the agent worker boot marker — required before any UI interaction,
  // because the /checklist extension is loaded during worker boot.
  await waitFor(
    cdpPort,
    async () => {
      const { stdout } = await execAsync(adbBin(), ["logcat", "-d"], {
        maxBuffer: 32 * 1024 * 1024,
      });
      return stdout.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );

  return cdpPort;
}

/**
 * Fill a React-controlled textarea via CDP.
 *
 * Playwright's `fill` does this for us in E2E tests. For CDP we must:
 *  1. Focus the element.
 *  2. Use the React internal setter hack to update the controlled value.
 *  3. Dispatch an 'input' event so React's onChange fires.
 *
 * This is the same technique used by Playwright and Puppeteer internally for
 * React controlled inputs.
 */
const FILL_EDITOR_SCRIPT = (value: string) => `
(function() {
  const textarea = document.querySelector('textarea');
  if (!textarea) throw new Error('textarea not found');
  const nativeInputValueSetter = Object.getOwnPropertyDescriptor(
    window.HTMLTextAreaElement.prototype, 'value'
  ).set;
  nativeInputValueSetter.call(textarea, ${JSON.stringify(value)});
  textarea.dispatchEvent(new Event('input', { bubbles: true }));
  textarea.dispatchEvent(new Event('change', { bubbles: true }));
})()
`;

/**
 * Submit the editor by dispatching a keydown/keypress/keyup sequence for Enter
 * without Shift (the Shift+Enter combination inserts a newline in this app).
 */
const SUBMIT_EDITOR_SCRIPT = `
(function() {
  const textarea = document.querySelector('textarea');
  if (!textarea) throw new Error('textarea not found');
  textarea.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', bubbles: true, shiftKey: false }));
  textarea.dispatchEvent(new KeyboardEvent('keyup', { key: 'Enter', code: 'Enter', bubbles: true, shiftKey: false }));
})()
`;

/**
 * Poll until `.slash-dropdown-name` contains text matching the pattern,
 * or until timeoutMs elapses.
 */
function makeWaitForSlashDropdownScript(namePattern: string, timeoutMs: number): string {
  return `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const names = [...document.querySelectorAll('.slash-dropdown-name')].map(el => el.textContent || '');
    if (names.some(n => n.includes(${JSON.stringify(namePattern)}))) return true;
    await new Promise(r => setTimeout(r, 100));
  }
  return false;
})()
`.trim();
}

/**
 * Poll until `.msg-checklist` count reaches `expectedCount`, then return true.
 */
function makeWaitForChecklistCountScript(expectedCount: number, timeoutMs: number): string {
  return `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const count = document.querySelectorAll('.msg-checklist').length;
    if (count >= ${expectedCount}) return count;
    await new Promise(r => setTimeout(r, 200));
  }
  return document.querySelectorAll('.msg-checklist').length;
})()
`.trim();
}

/**
 * Click the checkbox at `checkboxIndex` inside the `.msg-checklist` at `entryIndex`.
 */
const makeClickCheckboxScript = (entryIndex: number, checkboxIndex: number) => `
(function() {
  const entries = document.querySelectorAll('.msg-checklist');
  const entry = entries[${entryIndex}];
  if (!entry) throw new Error('checklist entry ${entryIndex} not found — entries: ' + entries.length);
  const boxes = entry.querySelectorAll('input[type="checkbox"]');
  const box = boxes[${checkboxIndex}];
  if (!box) throw new Error('checkbox ${checkboxIndex} not found in entry ${entryIndex} — boxes: ' + boxes.length);
  box.click();
})()
`;

/**
 * Return checked state of checkbox at `checkboxIndex` inside `.msg-checklist[entryIndex]`.
 */
const makeGetCheckboxCheckedScript = (entryIndex: number, checkboxIndex: number) => `
(function() {
  const entries = document.querySelectorAll('.msg-checklist');
  const entry = entries[${entryIndex}];
  if (!entry) return null;
  const boxes = entry.querySelectorAll('input[type="checkbox"]');
  const box = boxes[${checkboxIndex}];
  if (!box) return null;
  return box.checked;
})()
`;

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

let cdpPort = 0;

describe("android checklist-interactive — round-trip on real WebView", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error(
        "No emulator/device attached. Run `emulator -avd <name>` first.",
      );
    }
    cdpPort = await bootApp();
  }, 180_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "step 1 — /checklist slash command appears in the dropdown after typing '/'",
    async () => {
      // Type "/" into the editor to open the slash dropdown.
      await evaluateInTarget(cdpPort, "page", FILL_EDITOR_SCRIPT("/"));

      const found = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForSlashDropdownScript("checklist", 10_000),
      )) as boolean;

      expect(
        found,
        "/checklist command did not appear in slash dropdown after typing '/'. " +
          "The sample-checklist extension may not have loaded during worker boot.",
      ).toBe(true);

      // Clear the editor before the next step.
      await evaluateInTarget(cdpPort, "page", FILL_EDITOR_SCRIPT(""));
    },
    30_000,
  );

  it(
    "step 2 — typing '/checklist a, b, c' and submitting renders a .msg-checklist",
    async () => {
      // Fill the editor with the command.
      await evaluateInTarget(cdpPort, "page", FILL_EDITOR_SCRIPT("/checklist a, b, c"));

      // Dismiss the slash dropdown with Escape, then submit with Enter — matching
      // what the Playwright E2E test does.
      await evaluateInTarget(
        cdpPort,
        "page",
        `(function() {
          const textarea = document.querySelector('textarea');
          if (!textarea) throw new Error('textarea not found');
          textarea.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true }));
          textarea.dispatchEvent(new KeyboardEvent('keyup', { key: 'Escape', code: 'Escape', bubbles: true }));
        })()`,
      );

      // Submit.
      await evaluateInTarget(cdpPort, "page", SUBMIT_EDITOR_SCRIPT);

      // Wait for at least one .msg-checklist to appear.
      const count = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForChecklistCountScript(1, 15_000),
      )) as number;

      expect(
        count,
        ".msg-checklist did not appear after submitting /checklist command",
      ).toBeGreaterThanOrEqual(1);
    },
    30_000,
  );

  it(
    "step 3 — clicking middle checkbox (item 'b') produces a second .msg-checklist with it checked",
    async () => {
      // Verify we start with exactly 1 checklist entry.
      const initialCount = (await evaluateInTarget(
        cdpPort,
        "page",
        `document.querySelectorAll('.msg-checklist').length`,
      )) as number;
      expect(initialCount, "expected exactly 1 checklist entry before clicking").toBe(1);

      // Click the second checkbox (index 1 = item 'b').
      await evaluateInTarget(cdpPort, "page", makeClickCheckboxScript(0, 1));

      // Wait for a second .msg-checklist to appear.
      const newCount = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForChecklistCountScript(2, 15_000),
      )) as number;

      expect(
        newCount,
        "a second .msg-checklist did not appear after clicking checkbox — " +
          "custom_entry_action postMessage path may be broken on Android WebView",
      ).toBeGreaterThanOrEqual(2);

      // The second entry's checkbox at index 1 (item 'b') must be checked.
      const isChecked = (await evaluateInTarget(
        cdpPort,
        "page",
        makeGetCheckboxCheckedScript(1, 1),
      )) as boolean | null;

      expect(
        isChecked,
        "checkbox 'b' in the second .msg-checklist entry is not checked — " +
          "toggle state was not propagated correctly",
      ).toBe(true);
    },
    30_000,
  );
});
