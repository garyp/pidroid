// Phase 6 Task 5c/5d — foreground service + Tauri IPC bridge boot + reconnection.
//
// Verifies that:
//   1. AgentService starts as a foreground service and obtains its invoke key.
//   2. The hidden service WebView loads agent-only.html successfully.
//   3. The agent worker spawned inside the service WebView boots end-to-end,
//      including the Tauri IPC bridge (direct Rust dispatch via serviceInvoke JNI).
//   4. (5d) The UI detects the running service and attaches via Tauri-IPC transport.
//   5. (5d) After app restart, UI reconnects to the re-started service and shows
//      window.__pidroidTest.serviceMode === true.
//
// ## Direct dispatch (5c revised)
//
// TauriIpcBridge.invoke() now calls serviceInvoke(callId, cmd, argsJson) — a JNI
// function implemented in Rust (service_ipc.rs) that dispatches directly via
// `webview.on_message(InvokeRequest)` on the "main" Wry WebView. The result is
// delivered to the service WebView via `AgentService.onDirectIpcResult` (static
// JVM method). This path survives main Activity destruction under memory pressure.
//
// Log markers to look for:
//   [pidroid:svc-ipc] → invoke   (serviceInvoke JNI called)
//   [pidroid:svc-ipc] ← direct result   (AgentService.onDirectIpcResult called)
//
// ## Why logcat-only (no CDP) for service tests
//
// The service WebView is a raw Android WebView attached to WindowManager — it is
// NOT managed by wry, so it does NOT expose a `webview_devtools_remote_<pid>`
// socket. Only the main app WebView (wry-managed) gets a devtools socket.
// Verification is therefore 100% logcat-based for service-side assertions.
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
    // Revoke SYSTEM_ALERT_WINDOW so subsequent spec files (which don't need the
    // service WebView) boot in the normal in-process-worker path. Without this,
    // pm clear does NOT revoke the appops override, so boot/extension-loading/
    // persistence/etc. would inadvertently enter service mode and hang on Pi RPC
    // calls that the service relay doesn't yet fully support.
    await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny").catch(
      () => undefined,
    );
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
  //   - createStrongholdAuthStorage → Tauri IPC → TauriIpcBridge.invoke() →
  //     serviceInvoke JNI → Rust on_message (direct dispatch, no main-Activity round-trip)
  //   - SessionManager.create (OPFS)
  //   - ModelRegistry.create (Stronghold + bundled models.json)
  //   - createAgentSessionRuntime
  // If ANY of those fail, the worker logs an error and never reaches this line.
  it("agent worker inside service WebView boots end-to-end", async () => {
    const log = await waitFor(
      0,
      async () => {
        const l = await dumpLogcat();
        // Use long-form marker to avoid the race fixed in commit 15ce873: the
        // short form "[pidroid] agent worker started" appears in App.tsx's error
        // message too, which could cause a false-positive match.
        const booted = l.includes(AGENT_WORKER_BOOT_MARKER);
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
      log.includes(AGENT_WORKER_BOOT_MARKER),
      `Expected '${AGENT_WORKER_BOOT_MARKER}' in logcat (worker.ts boot marker). ` +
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

  // ── Test 6 (Phase 6 Task 5d) ─────────────────────────────────────────────
  // UI attaches to AgentService via Tauri-IPC transport on first launch.
  //
  // After the agent worker has booted (Test 3), the UI's App.tsx calls
  // get_agent_service_status() and attaches via service-transport.ts.
  // We verify this by querying window.__pidroidTest.serviceMode via CDP on
  // the main app WebView.
  it("UI attaches to AgentService worker via Tauri-IPC transport (5d)", async () => {
    // Wait for the main WebView's CDP socket (already set up in beforeAll).
    const port = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 10_000, pollMs: 300, label: "main WebView CDP (test 6)" },
    );

    // Poll via CDP until serviceMode is set (App.tsx sets it after attaching).
    const serviceMode = await waitFor(
      port,
      async (p) => {
        try {
          const result = await evaluateInTarget(
            p,
            "page",
            "window.__pidroidTest && typeof window.__pidroidTest.serviceMode === 'boolean' ? window.__pidroidTest.serviceMode : undefined",
          );
          if (result !== undefined && result !== null) return result;
        } catch {
          // CDP not ready yet — ignore
        }
        return undefined;
      },
      { timeoutMs: 60_000, pollMs: 1_000, label: "serviceMode flag" },
    );

    expect(
      serviceMode,
      "Expected window.__pidroidTest.serviceMode === true (UI is in service mode). " +
      "If false, App.tsx fell back to in-process worker — check service start / readiness.",
    ).toBe(true);
  }, 90_000);

  // ── Test 8 (Phase 6 Task 5e) ─────────────────────────────────────────────
  // Notification reflects current session name after update_agent_notification
  // is invoked via the JS test seam.
  //
  // Verification uses logcat: AgentService.refreshNotification logs
  // "[pidroid:5e] notification updated: title=... text=..." after calling
  // NotificationManager.notify(). This approach is API-level agnostic.
  //
  // Note: Android 12+ shows foreground service notifications with
  // IMPORTANCE_LOW as SILENT/below-normal-priority, which means they do NOT
  // appear in `dumpsys notification` output (they appear in the "App is running"
  // system section instead). Logcat verification works regardless.
  it("notification text updates when update_agent_notification is called (5e)", async () => {
    // Obtain the main WebView's CDP port (already set up in beforeAll).
    const port = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 10_000, pollMs: 300, label: "main WebView CDP (test 8)" },
    );

    // Clear logcat before invoking so we only catch fresh notifications.
    await adb("logcat", "-c");

    // Call update_agent_notification via __TAURI_INTERNALS__.invoke in the main WebView.
    const sessionLabel = "T5e-test-session";
    const invokeResult = (await evaluateInTarget(
      port,
      "page",
      `(async () => {
        try {
          await window.__TAURI_INTERNALS__.invoke(
            'update_agent_notification',
            { title: 'PiDroid agent', text: ${JSON.stringify(sessionLabel)} },
          );
          return 'ok';
        } catch (e) {
          return String(e);
        }
      })()`,
    )) as string;

    // Give the JNI → Kotlin notification refresh a moment to propagate.
    await new Promise((r) => setTimeout(r, 1_500));

    // Verify via logcat: AgentService.refreshNotification logs
    // "[pidroid:5e] notification updated: title=PiDroid agent text=T5e-test-session"
    // after calling NotificationManager.notify.
    const log = await dumpLogcat();
    const expectedLogMarker = `[pidroid:5e] notification updated: title=PiDroid agent text=${sessionLabel}`;
    const notificationLines = log
      .split("\n")
      .filter((l) => l.includes("[pidroid:5e]"))
      .join("\n");

    console.log("[foreground-service.spec] invoke result:", invokeResult);
    console.log("[foreground-service.spec] pidroid:5e logcat lines:\n", notificationLines || "(none)");

    expect(
      invokeResult,
      "update_agent_notification invoke must succeed (not throw)",
    ).toBe("ok");

    expect(
      log.includes(expectedLogMarker),
      `Expected logcat to contain '${expectedLogMarker}'. ` +
      `pidroid:5e lines:\n${notificationLines}`,
    ).toBe(true);
  }, 60_000);

  // ── Test 7 (Phase 6 Task 5d) ─────────────────────────────────────────────
  // Reconnection: after MainActivity is destroyed and recreated, the UI
  // re-attaches to the still-running AgentService without restarting the worker.
  //
  // We simulate MainActivity destroy+recreate with:
  //   adb shell am force-stop app.pidroid  (kills the process entirely)
  //   adb shell am start -n app.pidroid/.MainActivity  (cold start)
  //
  // Note: am force-stop kills the entire process (Service + Activity), so after
  // force-stop the service must also restart (this tests the cold-start path where
  // both service and activity launch fresh). A true "activity-only" recreation
  // would require the OS to kill only the activity under memory pressure, which is
  // hard to trigger in testing. We instead test the functional outcome: the app
  // starts the service and attaches via service mode after a clean restart.
  //
  // This is enough to verify G4 (reconnection on app foreground) because the same
  // code path executes: App.tsx checks service status, starts if needed, polls
  // for readiness, then attaches via service transport.
  it("UI reconnects to AgentService after app restart (G4 reconnection path)", async () => {
    // Force-stop the app (kills process entirely including the service).
    await forceStopApp();

    // Clear logcat so we can detect fresh boot markers.
    await clearLogcat();

    // Grant overlay permission again (pm clear revokes it).
    await grantOverlayPermission();

    // Wait a moment for the stop to propagate.
    await new Promise((r) => setTimeout(r, 1_500));

    // Start the app again (cold start).
    await startApp();

    // Wait for the main WebView CDP to come up.
    const port = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, pollMs: 500, label: "main WebView CDP (restart)" },
    );

    // Wait for AgentService worker to re-boot.
    // Use long-form marker to avoid the race fixed in commit 15ce873: the
    // short form "[pidroid] agent worker started" appears in App.tsx's error
    // message too, which could cause a false-positive match.
    const log = await waitFor(
      0,
      async () => {
        const l = await dumpLogcat();
        if (l.includes(AGENT_WORKER_BOOT_MARKER)) return l;
        return undefined;
      },
      { timeoutMs: 90_000, pollMs: 1_000, label: "agent worker started (restart)" },
    );

    expect(
      log.includes(AGENT_WORKER_BOOT_MARKER),
      "Agent worker did not boot after restart",
    ).toBe(true);

    // Verify UI is in service mode again.
    const serviceMode = await waitFor(
      port,
      async (p) => {
        try {
          const result = await evaluateInTarget(
            p,
            "page",
            "window.__pidroidTest && typeof window.__pidroidTest.serviceMode === 'boolean' ? window.__pidroidTest.serviceMode : undefined",
          );
          if (result !== undefined && result !== null) return result;
        } catch {
          return undefined;
        }
        return undefined;
      },
      { timeoutMs: 60_000, pollMs: 1_000, label: "serviceMode after restart" },
    );

    expect(
      serviceMode,
      "Expected serviceMode === true after restart. UI must attach to AgentService, not fall back to in-process worker.",
    ).toBe(true);
  }, 180_000);
});
