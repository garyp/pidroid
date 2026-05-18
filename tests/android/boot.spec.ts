// First emulator-driven spec — proves the harness end-to-end. The Phase 4a
// fixes we landed this session (Tauri-IPC proxy, process shim, OPFS handle
// priming, etc.) only matter on a real Android WebView — so this spec runs
// the real APK on a connected emulator and inspects the worker via CDP.
//
// Requires:
//   - An emulator/device attached (`adb devices` lists at least one).
//   - The Tauri APK installed (e.g. via `tauri android dev` once, or via the
//     `test:android` script which builds + installs).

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
  startApp,
  waitFor,
} from "./helpers/emulator";

let cdpPort = 0;

describe("android boot", () => {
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
    // Wait for the WebView's CDP socket to appear (the app must be up and
    // the WebView initialised). 30s is generous for the cold WebView start.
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
  }, 60_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it("the page and worker contexts come up", async () => {
    const targets = await waitFor(
      cdpPort,
      async (p) => {
        const list = await listCdpTargets(p);
        const hasPage = list.some((t) => t.type === "page" && t.url.includes("tauri.localhost"));
        const hasWorker = list.some((t) => t.type === "worker");
        return hasPage && hasWorker ? list : undefined;
      },
      { timeoutMs: 30_000, label: "page+worker CDP targets" },
    );
    expect(targets.length).toBeGreaterThanOrEqual(2);
  });

  it("React mounts and renders the four tabs", async () => {
    const labels = await waitFor(
      cdpPort,
      async (p) => {
        const found = (await evaluateInTarget(
          p,
          "page",
          "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
        )) as string | undefined;
        if (!found || found === "[]") return undefined;
        return JSON.parse(found) as string[];
      },
      { timeoutMs: 15_000, label: "tab buttons" },
    );
    expect(labels).toEqual(["Chat", "Sessions", "Settings", "Diagnostics"]);
  });

  it("Pi RPC round-trip reaches the worker (proves worker IPC is alive)", async () => {
    // This is the regression test for the Phase-4a-on-Android Tauri-IPC
    // bug: Wry doesn't inject __TAURI_INTERNALS__ into Web Workers, so
    // the worker uses our postMessage-based proxy. We exercise the proxy
    // end-to-end indirectly — send a Pi RPC `list_sessions` from the
    // main page (where PiRpcClient lives) and assert the worker
    // responds. Worker boot, Stronghold-via-proxy, and the Pi RPC
    // handshake all have to work for this to succeed.
    //
    // Direct CDP eval inside the worker target hangs on Chromium — workers
    // start in a waiting-for-debugger state that our shim doesn't unfreeze.
    // Pi RPC round-trip is the stronger test anyway.
    const result = await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        // Wait for the React app to mount and expose its client. We don't
        // export it directly, so reach in via a registered side effect:
        // the boot session_switched event is captured by every PiRpcClient
        // subscriber. Trigger list_sessions via a new transient client by
        // creating a Worker port shim — easiest path is to drive the UI.
        const findClient = () => {
          // The simplest way to access the live PiRpcClient is to navigate
          // to the Sessions tab, which forces a list_sessions call and
          // updates the DOM with a known empty state.
          return new Promise((resolve, reject) => {
            const deadline = Date.now() + 8000;
            (function poll() {
              const sessionsBtn = [...document.querySelectorAll('button.tab')]
                .find(b => b.textContent.trim() === 'Sessions');
              if (sessionsBtn) { sessionsBtn.click(); return resolve(true); }
              if (Date.now() > deadline) return reject(new Error('Sessions tab not mounted'));
              setTimeout(poll, 100);
            })();
          });
        };
        await findClient();
        // After clicking Sessions, SessionsView mounts and calls listSessions().
        // Wait for the "No sessions yet." text to appear or the row count to settle.
        const deadline = Date.now() + 12000;
        while (Date.now() < deadline) {
          const text = document.body.innerText || '';
          if (text.includes('No sessions yet')) return 'no-sessions';
          if (document.querySelectorAll('.session-row').length > 0) return 'has-sessions';
          await new Promise(r => setTimeout(r, 200));
        }
        throw new Error('listSessions did not resolve');
      })()`,
    );
    expect(result === "no-sessions" || result === "has-sessions").toBe(true);
  });

  it("agent worker boots without uncaught errors", async () => {
    // The Phase 4a worker.ts logs "[pidroid] agent worker started" only
    // after init() completes (Stronghold, OPFS, runtime, prune sweep).
    // Wait for it in logcat — its absence means a regression in any of
    // those steps.
    await waitFor(
      cdpPort,
      async () => {
        const log = await dumpLogcat();
        return log.includes("[pidroid] agent worker started") ? true : undefined;
      },
      { timeoutMs: 30_000, label: "agent worker boot marker" },
    );

    // Surface any uncaught errors in case the boot succeeded but something
    // else went wrong along the way.
    const log = await dumpLogcat();
    const uncaught = log
      .split("\n")
      .filter((line) => /E Tauri\/Console.*Uncaught/.test(line))
      // Vite dev-mode WebSocket reconnect chatter is non-fatal noise.
      .filter((line) => !line.includes("WebSocket connection"));
    expect(uncaught, uncaught.join("\n")).toEqual([]);
  });
});
