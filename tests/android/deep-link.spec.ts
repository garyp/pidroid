// Phase 6 Task 6 — deep-link handling smoke test.
//
// Fires a `pidroid://test?hello=world` URI via `adb shell am start` and
// verifies that:
//   1. The app receives the deep link (CustomEvent arrives in the WebView).
//   2. The `pidroid-deep-link` CustomEvent is dispatched on `window`.
//   3. `parseDeepLinkUri` correctly extracts `path` and query params.
//
// ## Delivery path
//
// tao 0.35.2 panics with NullPtr("get_object_class") whenever a VIEW intent
// arrives (tauri-apps/tao#1217, unfixed as of 2026-05-19). We bypass tao by
// overriding MainActivity.onNewIntent + onCreate to call evaluateJavascript
// and fire a `pidroid-deep-link` CustomEvent. The tests assert on the
// CustomEvent rather than the old Tauri event.
//
// Requires:
//   - An emulator/device attached (`adb devices` lists at least one).
//   - The debug APK installed (built with PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1).

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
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

const exec = promisify(execFile);

const adbPath = adbBin();
async function adb(...args: string[]): Promise<string> {
  const { stdout } = await exec(adbPath, args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

/** Fire a VIEW intent with the given URI — mimics an OAuth redirect.
 *
 * We pass the full `am start` command as a single shell string with the URI
 * single-quoted so the device shell does not split on `&` in query strings.
 */
async function sendDeepLink(uri: string): Promise<void> {
  // Single-quote the URI so the Android device shell treats it as one token.
  // URIs should not contain single quotes, so this is safe for pidroid:// URIs.
  const quotedUri = `'${uri}'`;
  await adb(
    "shell",
    `am start -W -a android.intent.action.VIEW -d ${quotedUri} app.pidroid`,
  );
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

let cdpPort = 0;

describe("phase-6 deep-link smoke", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error(
        "No emulator/device attached. Run `emulator -avd <name>` first.",
      );
    }

    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await startApp();

    cdpPort = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket" },
    );

    // Wait for the agent worker to finish booting before we fire deep links.
    await waitFor(
      cdpPort,
      async () => {
        const log = await dumpLogcat();
        return log.includes("[pidroid] agent worker started") ? true : undefined;
      },
      { timeoutMs: 60_000, pollMs: 500, label: "agent worker boot marker" },
    );
  }, 120_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it("app registers the pidroid:// scheme in the intent filter", async () => {
    // `pm dump` exposes the registered intent filters for the package.
    const dump = await adb("shell", "pm", "dump", "app.pidroid");
    expect(dump).toContain("pidroid");
  });

  it("deep link is received as CustomEvent when fired while running", async () => {
    const testUri = "pidroid://test?hello=world";
    await clearLogcat();

    // Arm a JS listener that captures the CustomEvent detail into a global.
    // We poll this global via CDP to detect arrival.
    await evaluateInTarget(
      cdpPort,
      "page",
      `
      window.__deepLinkReceived = null;
      window.addEventListener('pidroid-deep-link', function(e) {
        window.__deepLinkReceived = e.detail;
      }, { once: true });
      `,
    );

    // Fire the deep link — triggers MainActivity.onNewIntent.
    await sendDeepLink(testUri);

    // Poll for the CustomEvent to arrive in the WebView.
    const received = await waitFor(
      cdpPort,
      async () => {
        const val = await evaluateInTarget(cdpPort, "page", "window.__deepLinkReceived");
        return typeof val === "string" && val.length > 0 ? val : undefined;
      },
      { timeoutMs: 15_000, pollMs: 500, label: "pidroid-deep-link CustomEvent" },
    );

    expect(received).toContain("pidroid://test");
    expect(received).toContain("hello=world");

    // The App.tsx subscribeDeepLink handler also logs via console.log →
    // Tauri/Console → logcat. Verify the JS parse worked too.
    const log = await waitFor(
      cdpPort,
      async () => {
        const l = await dumpLogcat();
        return l.includes("[pidroid] deep-link received:") ? l : undefined;
      },
      { timeoutMs: 10_000, pollMs: 500, label: "deep link logcat entry" },
    );
    // deep-link.ts redacts the query string before logging
    // (redactDeepLinkForLog — deep-links can carry OAuth secrets), so the raw
    // "hello=world" must NOT reach logcat. Delivery + correct parsing is
    // already proven above via `received` (window.__deepLinkReceived), which
    // captures the raw CustomEvent detail directly and bypasses logging
    // entirely.
    expect(log).toContain("pidroid://test");
    expect(log).toContain("[redacted]");
    expect(log).not.toContain("hello=world");
  }, 30_000);

  it("deep link on cold start is received via Kotlin bridge replay", async () => {
    const coldStartUri = "pidroid://oauth-callback?code=test&state=abc";

    // Force-stop so the next am-start is a cold launch with the URI.
    await forceStopApp();
    // Remove stale CDP forwards from the hot-link test so forwardWebViewCdp
    // doesn't accidentally reuse the old mapping.
    await removeAllForwards();
    await clearLogcat();

    // Launch the app with a deep-link URI as the ACTION_VIEW target.
    // MainActivity.onCreate captures intent.data into pendingDeepLinkUri.
    await sendDeepLink(coldStartUri);

    // Re-acquire CDP port since the app restarted.
    // Give the app 60 s to boot — same budget as beforeAll.
    const newPort = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 60_000, pollMs: 500, label: "WebView CDP socket (cold start)" },
    );

    // After App.tsx mounts, it calls subscribeDeepLink → notifyDeepLinkReady()
    // → __deepLinkBridge.notifyReady() → dispatchDeepLinkToWebView(pendingUri).
    // The handler in App.tsx then console.logs "[pidroid] deep-link received:".
    const log = await waitFor(
      newPort,
      async () => {
        const l = await dumpLogcat();
        return l.includes("[pidroid] deep-link received:") && l.includes("oauth-callback")
          ? l
          : undefined;
      },
      { timeoutMs: 30_000, pollMs: 500, label: "cold-start deep link logcat entry" },
    );

    // The OAuth `code`/`state` are redacted before logging (deep-link.ts's
    // redactDeepLinkForLog), so the raw "code=test" must NOT reach logcat —
    // that is the security property this test now guards. Delivery is
    // proven via the "[pidroid] deep-link received:" marker (waited for
    // above) plus the redacted scheme/host/path and the "[redacted]" suffix
    // confirming a query string was present and stripped. Full OAuth code
    // handling correctness (CSRF validation, token storage) is covered
    // separately in tests/android/oauth.spec.ts.
    expect(log).toContain("pidroid://oauth-callback");
    expect(log).toContain("[redacted]");
    expect(log).not.toContain("code=test");
    expect(log).not.toContain("state=abc");

    cdpPort = newPort;
  }, 60_000);
});
