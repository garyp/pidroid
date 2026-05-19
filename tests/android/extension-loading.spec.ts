/**
 * Gap 1 (Android emulator): Verify that `new Function(source)` is NOT blocked
 * by Android WebView CSP when evaluating extension bundles.
 *
 * Android WebView 148 ships with a stricter CSP sandbox that can silently
 * suppress eval/new-Function calls depending on the Content-Security-Policy
 * header. OPFSResourceLoader.loadExtensionsAsync() uses:
 *
 *   new Function("module", "exports", source)(mod, mod.exports)
 *
 * This test writes a minimal extension to OPFS via the async OPFS DOM API
 * (same layer that __pidroidTest.writeOPFS uses), reboots the app so the
 * worker runs loadExtensionsAsync(), then checks:
 *   1. No "EvalError" or CSP-blocked error in logcat.
 *   2. The get_commands Pi RPC returns the extension-registered command.
 *
 * The test runs on the real debug APK (not a browser stub), exercising the
 * actual Chromium WebView that ships on the emulator.
 */

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listCdpTargets,
  listDevices,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

// A minimal valid extension that registers one command via the CommonJS shim.
// OPFSResourceLoader calls: new Function("module", "exports", source)(mod, mod.exports)
// The factory must be assigned to module.exports.
const VALID_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerCommand("android-test-cmd", {
    description: "Extension loaded on Android WebView",
    handler: async function() {}
  });
};
`.trim();

// Helper: wait for the WebView CDP socket to come up.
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

// Helper: wait until window.__pidroidTest is available on the page.
async function waitForTestSeam(port: number): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      const has = (await evaluateInTarget(
        p,
        "page",
        "typeof window.__pidroidTest?.writeOPFS === 'function'",
      )) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 15_000, label: "window.__pidroidTest.writeOPFS available" },
  );
}

// Helper: wait for the worker boot marker in logcat.
async function waitForWorkerBoot(port: number): Promise<void> {
  await waitFor(
    port,
    async () => {
      const log = await dumpLogcat();
      return log.includes("[pidroid] agent worker started") ? true : undefined;
    },
    { timeoutMs: 30_000, label: "agent worker boot marker" },
  );
}

// Script that calls get_commands via Pi RPC and returns the serialised list.
// Polls until get_commands resolves (the worker must be up) or times out.
const POLL_GET_COMMANDS = `
(async () => {
  const deadline = Date.now() + 15000;
  // Wait for the sessions tab to appear — proxy for "client is mounted".
  while (Date.now() < deadline) {
    const sessionsBtn = [...document.querySelectorAll('button.tab')]
      .find(b => b.textContent.trim() === 'Sessions');
    if (sessionsBtn) break;
    await new Promise(r => setTimeout(r, 100));
  }
  // Now poll until get_commands returns a non-empty list.
  // We wait for /slash-dropdown-item to appear by filling "/" in the textarea.
  const textarea = document.querySelector('textarea, [placeholder]');
  if (!textarea) return 'no-textarea';
  textarea.value = '/';
  textarea.dispatchEvent(new Event('input', { bubbles: true }));
  textarea.dispatchEvent(new Event('change', { bubbles: true }));
  while (Date.now() < deadline) {
    const items = document.querySelectorAll('.slash-dropdown-name');
    const names = [...items].map(el => el.textContent.trim());
    if (names.length >= 3) return JSON.stringify(names);
    await new Promise(r => setTimeout(r, 200));
  }
  return 'timeout';
})()
`.trim();

let cdpPort = 0;

describe("android extension loading — new Function CSP check", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }

    // Start the app with a clean state so there are no stale extensions.
    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await startApp();

    cdpPort = await waitForWebView();

    // Wait for the test seam to be available (main thread is up).
    await waitForTestSeam(cdpPort);

    // Write the extension bundle into OPFS via the DOM OPFS API (same as
    // __pidroidTest.writeOPFS, but called via CDP evaluate to avoid depending
    // on the seam for the write itself — we want to verify the seam's own
    // writeOPFS is available, and also confirm the raw OPFS write path works).
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const root = await navigator.storage.getDirectory();
        const resDir = await root.getDirectoryHandle('resources', { create: true });
        const extDir = await resDir.getDirectoryHandle('extensions', { create: true });
        const fh = await extDir.getFileHandle('android-test-ext.js', { create: true });
        const wh = await fh.createWritable();
        await wh.write(${JSON.stringify(VALID_EXTENSION_JS)});
        await wh.close();
      })()`,
    );

    // Restart the app so the worker boots with the extension file in OPFS.
    await forceStopApp();
    await clearLogcat();
    await startApp();
    cdpPort = await waitForWebView();

    // Wait for the agent worker to boot (which runs loadExtensionsAsync).
    await waitForWorkerBoot(cdpPort);
  }, 120_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it("new Function() is not blocked by Android WebView CSP", async () => {
    // If new Function is blocked, the worker logs an EvalError or CSP violation.
    const log = await dumpLogcat();
    const evalErrors = log
      .split("\n")
      .filter((line) => /EvalError|Content Security Policy.*eval|new Function/.test(line));

    expect(
      evalErrors,
      `Unexpected eval/CSP errors in logcat:\n${evalErrors.join("\n")}`,
    ).toHaveLength(0);
  });

  it("extension_error event is NOT emitted for the valid extension", async () => {
    // If new Function succeeded, the worker emits no extension_error for our bundle.
    const log = await dumpLogcat();
    const extErrors = log
      .split("\n")
      .filter(
        (line) =>
          line.includes("extension_error") && line.includes("android-test-ext.js"),
      );

    expect(
      extErrors,
      `Extension load errors found in logcat:\n${extErrors.join("\n")}`,
    ).toHaveLength(0);
  });

  it("extension-registered command /android-test-cmd appears in get_commands", async () => {
    // Wait for the tab bar to render first.
    await waitFor(
      cdpPort,
      async (p) => {
        const targets = await listCdpTargets(p);
        const hasPage = targets.some((t) => t.type === "page");
        return hasPage ? true : undefined;
      },
      { timeoutMs: 15_000, label: "page CDP target" },
    );

    const result = (await evaluateInTarget(
      cdpPort,
      "page",
      POLL_GET_COMMANDS,
    )) as string;

    expect(result, "get_commands must return a list").not.toBe("timeout");
    expect(result, "get_commands must return a list").not.toBe("no-textarea");

    const commands = JSON.parse(result) as string[];
    expect(
      commands,
      `Expected /android-test-cmd in command list: ${JSON.stringify(commands)}`,
    ).toContain("/android-test-cmd");
  });
});
