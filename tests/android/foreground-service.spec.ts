// Phase 6 Task 5c — foreground service + Tauri IPC bridge boot verification.
//
// Verifies that:
//   1. AgentService starts as a foreground service and obtains its invoke key.
//   2. The hidden service WebView loads agent-only.html successfully.
//   3. The agent worker spawned inside the service WebView boots end-to-end,
//      including the Tauri IPC bridge (Stronghold init via __tauriBridge →
//      Rust.ipc → main WebView handler → __tauriServiceCallback round-trip).
//
// ## Why logcat-only (no CDP)
//
// The service WebView is a raw Android WebView attached to WindowManager — it is
// NOT managed by wry, so it does NOT expose a `webview_devtools_remote_<pid>`
// socket. Only the main app WebView (wry-managed) gets a devtools socket.
// Verification is therefore 100% logcat-based.
//
// ## SYSTEM_ALERT_WINDOW requirement
//
// createHiddenWebView() requires the SYSTEM_ALERT_WINDOW permission, which is a
// special permission that cannot be auto-granted by the app. For testing, grant
// it ahead of time via:
//
//   adb shell appops set app.pidroid SYSTEM_ALERT_WINDOW allow
//
// The global-setup.ts for android specs grants this automatically (see below).
// If the permission is missing, AgentService logs a warning and skips WebView
// creation — the test will fail at the agent-worker-boot assertion.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { existsSync } from "node:fs";
import { resolve } from "node:path";

const exec = promisify(execFile);

function adbBin(): string {
  const fromEnv = process.env["ADB"];
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  const fromSdk = resolve(
    process.env["ANDROID_HOME"] ?? `${process.env["HOME"]}/Android/Sdk`,
    "platform-tools/adb",
  );
  if (existsSync(fromSdk)) return fromSdk;
  return "adb";
}

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await exec(adbBin(), args, {
    maxBuffer: 32 * 1024 * 1024,
  });
  return stdout;
}

/**
 * Grant SYSTEM_ALERT_WINDOW via appops so AgentService can create the hidden
 * WebView. This is a "special permission" that normal installs cannot auto-grant.
 * In the emulator test environment we grant it before each suite run.
 */
async function grantOverlayPermission(): Promise<void> {
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "allow");
}

describe("foreground-service boot (Phase 6 Task 5c)", () => {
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
    // Grant the overlay permission before starting so AgentService can create
    // the hidden WebView. pm clear above revokes app-op overrides, so we must
    // re-grant after clearAppData.
    await grantOverlayPermission();
    await startApp();

    // Wait for the main app WebView's CDP socket — this means the main WebView
    // is up, which means MainActivity.onWebViewCreate has run and registered the
    // MainWebViewHolder. AgentService needs the main WebView to route IPC, so
    // we wait for it before probing logcat for service-specific markers.
    await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, pollMs: 500, label: "main WebView CDP socket" },
    );
  }, 90_000);

  afterAll(async () => {
    await forceStopApp();
  });

  // ── Test 1 ──────────────────────────────────────────────────────────────
  // AgentService starts and obtains the Tauri invoke key from Rust.
  // If the key is missing, the service calls stopSelf() and logs an error.
  it("AgentService obtains the Tauri invoke key from Rust", async () => {
    const log = await waitFor(
      0,
      async () => {
        const l = await dumpLogcat();
        const gotKey = l.includes("[pidroid] Service IPC bridge: invoke key obtained");
        const missingKey = l.includes("invoke key is empty");
        if (gotKey || missingKey) return l;
        return undefined;
      },
      {
        timeoutMs: 30_000,
        pollMs: 500,
        label: "service invoke key log line",
      },
    );

    const missingKey = log.includes("invoke key is empty");
    expect(
      missingKey,
      "Invoke key was empty — Tauri setup hook may not have run before AgentService.onCreate. " +
      "Check logcat for 'invoke key is empty' lines.",
    ).toBe(false);

    expect(
      log.includes("[pidroid] Service IPC bridge: invoke key obtained"),
      "Expected '[pidroid] Service IPC bridge: invoke key obtained' in logcat",
    ).toBe(true);
  }, 45_000);

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // Service WebView loads agent-only.html without a main-frame error.
  it("service WebView loads agent-only.html (no main-frame error)", async () => {
    const log = await waitFor(
      0,
      async () => {
        const l = await dumpLogcat();
        const pageFinished = l.includes("[pidroid] agent-only WebView page finished loading");
        const mainFrameError = l.includes("agent-only WebView main frame error");
        if (pageFinished || mainFrameError) return l;
        return undefined;
      },
      {
        timeoutMs: 30_000,
        pollMs: 500,
        label: "agent-only page finished / error",
      },
    );

    const mainFrameError = log.includes("agent-only WebView main frame error");
    expect(
      mainFrameError,
      "Main-frame error loading agent-only.html — check logcat for 'agent-only WebView main frame error'",
    ).toBe(false);

    expect(
      log.includes("[pidroid] agent-only WebView page finished loading"),
      "Expected '[pidroid] agent-only WebView page finished loading' in logcat",
    ).toBe(true);
  }, 45_000);

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // The agent worker inside the service WebView boots end-to-end.
  // This marker is emitted by worker.ts AFTER init() completes, which includes:
  //   - createStrongholdAuthStorage → Tauri IPC → TauriIpcBridge → Rust
  //   - SessionManager.create (OPFS)
  //   - ModelRegistry.create (Stronghold + bundled models.json)
  //   - createAgentSessionRuntime
  // If ANY of those fail, the worker logs an error and never reaches this line.
  it("agent worker inside service WebView boots end-to-end", async () => {
    const log = await waitFor(
      0,
      async () => {
        const l = await dumpLogcat();
        const booted = l.includes("[pidroid] agent worker started");
        const failed = l.includes("[pidroid] agent worker initialization failed");
        if (booted || failed) return l;
        return undefined;
      },
      {
        timeoutMs: 90_000,
        pollMs: 1_000,
        label: "agent worker boot / init error",
      },
    );

    const initFailed = log.includes("[pidroid] agent worker initialization failed");
    if (initFailed) {
      // Extract the failure line(s) from logcat to surface the root cause.
      const failLines = log
        .split("\n")
        .filter((l) => l.includes("[pidroid] agent worker initialization failed") || l.includes("[pidroid:svc-ipc]"))
        .join("\n");
      console.log("[foreground-service.spec] Worker init failure lines:\n", failLines);
    }

    expect(
      initFailed,
      "Agent worker initialization failed — check logcat for '[pidroid] agent worker initialization failed'",
    ).toBe(false);

    expect(
      log.includes("[pidroid] agent worker started"),
      "Expected '[pidroid] agent worker started' in logcat (worker.ts boot marker). " +
      "Worker may still be initialising or IPC bridge may have failed.",
    ).toBe(true);
  }, 120_000);

  // ── Test 4 ──────────────────────────────────────────────────────────────
  // No uncaught JS errors in the service WebView during boot.
  // The service WebView's console output goes to logcat as "Chromium" tags.
  it("no uncaught errors in the service WebView during boot", async () => {
    const log = await dumpLogcat();

    // The service WebView is a raw Android WebView; its console errors appear
    // as chromium log lines. Filter to lines that mention the agent-only page or
    // the tauri IPC stub specifically.
    const uncaught = log
      .split("\n")
      .filter((line) =>
        /Chromium.*Uncaught|Chromium.*Error/.test(line) ||
        /E.*Chromium.*agent-only/.test(line),
      )
      .filter((line) =>
        // Ignore Vite dev-mode WebSocket chatter (non-fatal).
        !line.includes("WebSocket connection"),
      )
      .join("\n");

    if (uncaught) {
      console.log("[foreground-service.spec] Uncaught errors in service WebView:\n", uncaught);
    }

    expect(uncaught, `Uncaught JS errors in service WebView:\n${uncaught}`).toBe("");
  }, 30_000);

  // ── Test 5 ──────────────────────────────────────────────────────────────
  // Diagnostic: dump all svc-ipc log lines (invoke/result round-trips) so
  // we can see IPC activity during agent worker init.
  // Always passes — diagnostic data only.
  it("(diagnostic) svc-ipc round-trip lines from logcat", async () => {
    const log = await dumpLogcat();

    const ipcLines = log
      .split("\n")
      .filter((l) =>
        l.includes("[pidroid:svc-ipc]") ||
        l.includes("[service-tauri-internals]") ||
        l.includes("[pidroid:agent-only]"),
      )
      .join("\n");

    if (ipcLines) {
      console.log("[foreground-service.spec] svc-ipc activity:\n", ipcLines);
    } else {
      console.log(
        "[foreground-service.spec] No svc-ipc lines found. " +
        "Service WebView may not have loaded or IPC was not exercised.",
      );
    }

    // Diagnostic-only — always passes.
    expect(typeof ipcLines).toBe("string");
  }, 30_000);
});
