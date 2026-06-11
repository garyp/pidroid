// Settings round-trip persistence test.
//
// Regression guard for the May 2026 "Bug 2" class: a setting saves to OPFS
// storage successfully but the worker boot logic doesn't read it back — it
// uses a hardcoded fallback instead.
//
// Real example: src/agent/worker.ts hardcoded `getModel("anthropic",
// "claude-haiku-4-5")` as the default. Users who saved "claude-sonnet-4-6" in
// Settings still got haiku for every new session. The setting WAS in OPFS —
// nobody read it at boot.
//
// Flow:
//   1. Boot app to clean state (clearAppData).
//   2. Inject a fake Anthropic API key via the test seam (real AuthStorage path).
//   3. Save a non-default model + thinking level via Pi RPC (set_model +
//      set_thinking_level). These are the same RPC commands SettingsView.handleSave
//      invokes, so this exercises the real production save path.
//   4. Read back via get_current_settings to confirm ACK.
//   5. Force-stop the app (does NOT clear app data — this is the persistence cycle).
//   6. Reopen the app and wait for the agent worker to fully boot
//      (including OPFS SettingsManager.read()).
//   7. Query get_current_settings again.
//   8. Assert: model + thinkingLevel are the saved values, not the hardcoded defaults.
//
// Why RPC-driven rather than UI-driven:
//   The bug is in the persistence layer (read-at-boot), not in the Settings UI
//   save handler. Driving via RPC (same path SettingsView uses) is more reliable
//   on Android and focuses the test on the actual regression surface.
//
// New test-seam helpers used:
//   sendSetModel(provider, modelId)    — thin wrapper over set_model Pi RPC
//   sendSetThinkingLevel(level)        — thin wrapper over set_thinking_level Pi RPC
//   Both are gated by PIDROID_TEST_SEAM=1, wired in App.tsx, typed in global.d.ts.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import type { CurrentSettingsResult } from "../../src/pi-rpc/types";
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
import { SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Boot helpers
// ---------------------------------------------------------------------------

/**
 * Boot the app to a known clean state (force-stop + clear data + start).
 * Returns the CDP port.
 */
async function bootAppClean(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView.
  // Forces App.tsx to use the in-process worker path, which has full Pi RPC
  // support including get_current_settings / set_model / set_thinking_level.
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  return waitForWorkerReady();
}

/**
 * Restart the app WITHOUT clearing app data (the persistence-cycle step).
 * Force-stops to flush in-memory state, then reboots.
 * Returns a fresh CDP port.
 */
async function restartApp(): Promise<number> {
  await forceStopApp();
  await clearLogcat();
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  return waitForWorkerReady();
}

/**
 * Wait for the WebView CDP socket and then for the agent worker boot marker
 * in logcat. The boot marker confirms that SettingsManager.read() has
 * completed — i.e. the persisted settings are live in the worker.
 *
 * Timeout 90s: accommodates the 15s AgentService fallback path in App.tsx
 * (service mode timeout + in-process worker boot ≈ 20s worst case).
 */
async function waitForWorkerReady(): Promise<number> {
  const cdpPort = await waitFor(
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

  await waitFor(
    cdpPort,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );

  return cdpPort;
}

/**
 * Wait until window.__pidroidTest.sendSetModel is available (which means
 * PiRpcClient is constructed and App.tsx has wired up the test-seam helpers)
 * AND isWorkerReady() is true (first session_switched received — worker is
 * fully booted and ready to handle get_current_settings).
 *
 * Two separate waitFor calls so we can diagnose which gate is the bottleneck
 * if the test times out.
 */
async function waitForTestSeam(cdpPort: number): Promise<void> {
  // Gate 1: PiRpcClient wired up (sendSetModel is the new helper added for
  // this spec; if this is missing the APK bundle predates our changes and the
  // test must rebuild with npm run test:android:build).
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
    { timeoutMs: 30_000, pollMs: 300, label: "test seam wired (sendSetModel routed to worker)" },
  );

  // Gate 2: Worker fully ready (session_switched received — getSettings will
  // return valid data). Poll for up to 30s beyond gate 1 (realistic additional
  // wait after PiRpcClient wires up is <2s for in-process worker).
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
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("settings round-trip persistence", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "model + thinkingLevel saved in run 1 are used by the worker in run 2",
    async () => {
      // Non-default values to save.
      // "claude-haiku-4-5" was the pre-Bug-2 hardcoded fallback; we use
      // "claude-sonnet-4-6" as the saved value so any hardcoded fallback is
      // immediately visible in the assertion failure message.
      const SAVED_MODEL = "claude-sonnet-4-6";
      const SAVED_PROVIDER = "anthropic";
      const SAVED_THINKING_LEVEL = "medium"; // default fresh-session level is "off"

      // ── Run 1: clean boot, save non-default settings ──────────────────────

      const cdpPort1 = await bootAppClean();
      await waitForTestSeam(cdpPort1);

      // Inject a fake Anthropic API key so the worker has a credential in
      // AuthStorage. Routes through Pi RPC → set_provider_api_key → AuthStorage,
      // which is the same path SettingsView.handleSave uses.
      const FAKE_KEY = `sk-test-settings-persistence-${Date.now()}`;
      await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => {
          await window.__pidroidTest.setProviderApiKey(${JSON.stringify(SAVED_PROVIDER)}, ${JSON.stringify(FAKE_KEY)});
        })()`,
      );

      // Save non-default model via set_model Pi RPC.
      // Mirrors SettingsView.handleSave: always sends set_model (idempotent).
      await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => {
          await window.__pidroidTest.sendSetModel(${JSON.stringify(SAVED_PROVIDER)}, ${JSON.stringify(SAVED_MODEL)});
        })()`,
      );

      // Save non-default thinking level via set_thinking_level Pi RPC.
      // The comment on this spec originally stated this was tested; this
      // assertion was missing until the May 2026 thinking-level bug was found.
      await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => {
          await window.__pidroidTest.sendSetThinkingLevel(${JSON.stringify(SAVED_THINKING_LEVEL)});
        })()`,
      );

      // Sanity read-back: confirm the model save was ACKed before we restart.
      const settingsAfterSave = (await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => JSON.stringify(await window.__pidroidTest.getSettings()))()`,
      )) as string;
      const parsedSave = JSON.parse(settingsAfterSave) as CurrentSettingsResult;

      expect(
        parsedSave.defaultModel,
        "sanity: saved model should be readable in same session via get_current_settings",
      ).toBe(SAVED_MODEL);

      // Brief settle so SettingsManager has flushed the sync-access-handle
      // write to OPFS before force-stop tears down the process.
      await new Promise((r) => setTimeout(r, 500));

      // ── Run 2: restart WITHOUT clearing data, verify settings survive ─────

      const cdpPort2 = await restartApp();
      await waitForTestSeam(cdpPort2);

      // Query get_current_settings after restart. This reads from SettingsManager
      // which reads from OPFS. A hardcoded-fallback bug would return "claude-haiku-4-5"
      // / "off" here instead of the saved values.
      const settingsAfterRestart = (await evaluateInTarget(
        cdpPort2,
        "page",
        `(async () => JSON.stringify(await window.__pidroidTest.getSettings()))()`,
      )) as string;
      const parsedRestart = JSON.parse(settingsAfterRestart) as CurrentSettingsResult;

      expect(
        parsedRestart.defaultModel,
        `model must survive force-stop + restart: expected "${SAVED_MODEL}", got "${parsedRestart.defaultModel}". ` +
          `This is the Bug-2 regression: worker.ts hardcoded a default model at boot instead of reading SettingsManager.`,
      ).toBe(SAVED_MODEL);

      expect(
        parsedRestart.defaultProvider,
        `provider must survive force-stop + restart: expected "${SAVED_PROVIDER}", got "${parsedRestart.defaultProvider}"`,
      ).toBe(SAVED_PROVIDER);

      expect(
        parsedRestart.defaultThinkingLevel,
        `thinkingLevel must survive force-stop + restart: expected "${SAVED_THINKING_LEVEL}", got "${parsedRestart.defaultThinkingLevel}". ` +
          `Root cause: set_thinking_level handler was not explicitly calling ` +
          `settingsManager.setDefaultThinkingLevel(), relying solely on the upstream ` +
          `setThinkingLevel guard (isChanging). After a restart the resumed session ` +
          `thinkingLevel already matches, so isChanging=false and the write was skipped.`,
      ).toBe(SAVED_THINKING_LEVEL);
    },
    // Two full boot cycles (90s budget each) + CDP overhead + 500ms settle.
    // Realistic: ~40s total (two ~20s worst-case boots). 240s is 6x headroom.
    240_000,
  );
});
