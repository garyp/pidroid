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
import { POLL_FOR_SESSIONS_RESULT } from "./fixtures/page-scripts";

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
        const hasPage = list.some(
          (t) =>
            t.type === "page" &&
            (t.url.includes("tauri.localhost") || t.url.includes("localhost:1420")),
        );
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
      // Service mode boot (WASM + Stronghold + SessionManager) can take up to 30 s
      // on a cold cache. 60 s is generous enough to avoid flaky timeouts.
      { timeoutMs: 60_000, label: "tab buttons" },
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
    const result = await evaluateInTarget(cdpPort, "page", POLL_FOR_SESSIONS_RESULT);
    expect(result === "no-sessions" || result === "has-sessions").toBe(true);
  });

  it("agent worker boots without uncaught errors", async () => {
    // The Phase 4a worker.ts logs "[pidroid] agent worker started" only
    // after init() completes (Stronghold, OPFS, runtime, prune sweep).
    // Wait for it in logcat — its absence means a regression in any of
    // those steps.
    // Match the exact log line from worker.ts:
    //   "[pidroid] agent worker started (Phase 4a — AgentSessionRuntime + OPFS sessions)"
    // NOT the error from App.tsx which says:
    //   "Timed out waiting for AgentService worker to become ready … Check logcat for
    //   '[pidroid] agent worker started'."
    // The distinguishing suffix "(Phase 4a" only appears in the real boot success log.
    await waitFor(
      cdpPort,
      async () => {
        const log = await dumpLogcat();
        return log.includes("[pidroid] agent worker started (Phase 4a") ? true : undefined;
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
