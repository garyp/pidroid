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
 *
 * Phase 2 added fail-closed extension pin enforcement (OPFSResourceLoader's
 * checkPin, backed here by the REAL Rust ExtensionPinStore — not a mock).
 * The seeded bundle must be pinned (name -> sha256(source), matching
 * src/agent/extension-hash.ts) BEFORE the reboot below, or the loader
 * refuses it as unpinned and none of the assertions in this file hold. The
 * pin is recorded via a real `pin_extension` invoke computed in-page from
 * the exact bundle text, mirroring tests/e2e/extension-loading.spec.ts's
 * fix for the same Phase-2 regression. The Rust pin store persists to disk,
 * so the pin recorded before the restart below is still there after it —
 * this also exercises pin persistence across a real app restart.
 *
 * UNVERIFIED ON-DEVICE: authored without a local Android emulator available
 * in this environment. Must be run in CI (or manually against an emulator)
 * before being trusted.
 */

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

// A minimal valid extension that registers one command via the CommonJS shim.
// OPFSResourceLoader calls: new Function("module", "exports", source)(mod, mod.exports)
// The factory must be assigned to module.exports.
//
// The leading manifest comment declares the "register-command" capability
// this bundle uses (Phase 3 capability scoping — see
// src/agent/extension-capabilities.ts): without a matching capability grant
// on the recorded pin, pi.registerCommand throws instead of registering. The
// pin_extension invoke below is what actually grants it (the manifest just
// keeps this fixture honest about what it needs, mirroring
// tests/e2e/extension-loading.spec.ts's fix for the same Phase-3 regression).
const VALID_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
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
        SEAM_WIRED_EXPR,
      )) as boolean;
      return has ? true : undefined;
    },
    // Service mode boot (WASM + Stronghold + SessionManager) can take up to 30 s.
    { timeoutMs: 60_000, label: "test seam wired (writeOPFS routed to worker)" },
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

// Script that calls get_commands via the test seam and returns the serialised list.
// Polls until __pidroidTest.getCommands resolves (the worker must be up) or times out.
const POLL_GET_COMMANDS = `
(async () => {
  const deadline = Date.now() + 20000;
  while (Date.now() < deadline) {
    if (typeof window.__pidroidTest?.getCommands === 'function') {
      try {
        const cmds = await window.__pidroidTest.getCommands();
        return JSON.stringify(cmds);
      } catch (e) {
        // Not ready yet — worker may still be booting; retry.
        await new Promise(r => setTimeout(r, 300));
        continue;
      }
    }
    await new Promise(r => setTimeout(r, 300));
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

    // Wait for the agent worker to boot so that App.tsx has replaced
    // window.__pidroidTest.writeOPFS with the worker-routed version.
    // Without this, writeOPFS would write to the main WebView's OPFS origin
    // (http://tauri.localhost/) while the agent worker (in the service WebView)
    // uses https://appassets.androidplatform.net/ — a different origin that
    // would not see the files.
    await waitForWorkerBoot(cdpPort);

    // Write the extension bundle into the worker's OPFS via the worker-routed
    // writeOPFS test-seam helper. This routes the write through the agent worker
    // so it lands in the correct OPFS origin (service WebView) regardless of
    // which WebView origin the main thread uses.
    await evaluateInTarget(
      cdpPort,
      "page",
      `window.__pidroidTest.writeOPFS(
        ['home', 'user', '.pi', 'resources', 'extensions', 'android-test-ext.js'],
        ${JSON.stringify(VALID_EXTENSION_JS)}
      )`,
    );

    // Pin it against the REAL Rust ExtensionPinStore (src-tauri/src/extension_pins.rs)
    // via a real `pin_extension` invoke, computing the sha256 in-page with
    // the same algorithm as src/agent/extension-hash.ts (Web Crypto SHA-256
    // over UTF-8 bytes -> lowercase hex). Phase 2's fail-closed loader
    // (OPFSResourceLoader's checkPin) refuses any unpinned bundle before
    // eval, so without this the extension would never load. window.__TAURI_
    // INTERNALS__ is only injected into the main document (see AGENTS.md's
    // "Workers don't get __TAURI_INTERNALS__ on Android" gotcha), which is
    // exactly the "page" CDP target used here. The Rust pin store persists
    // to disk, so this pin recorded BEFORE the app restart below is still
    // present after it — incidentally exercising pin persistence across a
    // real process restart too.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const encoded = new TextEncoder().encode(${JSON.stringify(VALID_EXTENSION_JS)});
        const hashBuffer = await crypto.subtle.digest('SHA-256', encoded);
        const hash = Array.from(new Uint8Array(hashBuffer))
          .map((b) => b.toString(16).padStart(2, '0'))
          .join('');
        await window.__TAURI_INTERNALS__.invoke('pin_extension', {
          name: 'android-test-ext',
          hash,
          capabilities: ['register-command'],
          approvedAtMs: Date.now(),
        });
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
    const result = (await evaluateInTarget(
      cdpPort,
      "page",
      POLL_GET_COMMANDS,
    )) as string;

    expect(result, "get_commands timed out waiting for worker to be ready").not.toBe("timeout");

    const commands = JSON.parse(result) as { name: string; description?: string; source: string }[];
    const names = commands.map((c) => c.name);
    expect(
      names,
      `Expected /android-test-cmd in command list: ${JSON.stringify(names)}`,
    ).toContain("/android-test-cmd");
  });
});
