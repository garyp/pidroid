// Android on-device verification for the cache-miss-notice feature (Task 7).
//
// REQUIRES A REAL EMULATOR/DEVICE — like every tests/android/*.spec.ts, this
// spec is not runnable in a sandbox without an Android SDK + running AVD (see
// `$HOME/Android/Sdk/platform-tools/adb devices`). An earlier revision (which
// asserted a bespoke `.msg-cache-miss` element) passed on an x86_64 emulator;
// this revision asserts the A2UI-rendered notice text instead (the notice is
// now an extension-owned A2UI widget, not a core React component) and has been
// re-run and confirmed passing on an x86_64 emulator (the on-device DOM shows
// "⚠ cache miss — 25k tokens (~$0.02) reprocessed · context changed above the
// cached prefix"). Re-run it via `npm run test:android` (or
// `npx vitest run --config vitest.android.config.ts tests/android/cache-miss-notice.spec.ts`)
// wherever an emulator is available.
//
// What it verifies: the built-in cache-miss-notices extension
// (src/extensions-default/cache-miss-notices.ts) appends a `cache_miss_notice`
// custom entry (non-LLM-context); the extension registers an A2UI widget
// factory, and the generic factory-gated custom-entry surface path renders it
// as an A2UI Text notice — when a turn reprocesses tokens that a
// prior turn had cached, detected at message_end by src/extensions-default/cache-miss.ts's
// detectCacheMiss. Always on; no user-facing toggle. This mirrors the real
// two-turn path exercised in Playwright, but drives the real worker
// under the actual Tauri IPC / Android WebView (CSP, MessagePort, real fs
// bridge) instead of Playwright's mocked Tauri IPC — the platform risk this
// layer exists to catch per AGENTS.md's three-layer test policy.
//
// Two-turn MOCK_CACHE sequence (src/stubs/llm-fetch-mock.ts sentinel format:
// [MOCK_CACHE:cacheRead:input:cacheWrite:reasoning:reply]):
//   Turn 1: [MOCK_CACHE:0:10000:15000:0:primed]     — writes to cache
//           (promptTokens = 10000 + 15000 = 25000).
//   Turn 2: [MOCK_CACHE:0:25000:0:0:reprocessed]    — reprocesses instead of
//           reading from cache (cacheRead=0, input=25000) -> missedTokens =
//           min(25000,25000) - 0 = 25000, above the 20,000-token
//           significant-miss threshold -> a real cache_miss_notice fires.
//
// Boot + credential/model seeding mirrors session-resume.spec.ts and
// copy-message.spec.ts: a freshly-cleared app has no stored credential and no
// active model, so sendPrompt would never reach the mock LLM (PIDROID_MOCK_LLM=1,
// set globally by global-setup.ts) and no assistant reply would render.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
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
// Boot helper (mirrors session-resume.spec.ts's bootAppClean/waitForWorkerReady)
// ---------------------------------------------------------------------------

/**
 * Boot the app to a known clean state (force-stop + clear data + start),
 * then wait for the WebView CDP socket and the agent worker boot marker.
 * Returns the CDP port.
 */
async function bootAppClean(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView.
  // Forces App.tsx to use the in-process worker path, which has full Pi RPC
  // support for all commands used in this spec.
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();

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
 * Wait until sendPrompt/setProviderApiKey/sendSetModel are wired (test seam
 * routed to the worker) AND isWorkerReady() is true (first session_switched
 * received) — same two-gate pattern as session-resume.spec.ts's
 * waitForTestSeam.
 */
async function waitForTestSeam(cdpPort: number): Promise<void> {
  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(p, "page", SEAM_WIRED_EXPR)) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "test seam wired (sendPrompt routed to worker)" },
  );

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

describe("cache-miss notice (Android)", () => {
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
    "renders a cache-miss notice (A2UI) end-to-end for a two-turn cache-miss sequence",
    async () => {
      const PROVIDER = "anthropic";
      const MODEL = "claude-haiku-4-5";
      const FAKE_KEY = `sk-test-cache-miss-${Date.now()}`;

      const cdpPort = await bootAppClean();
      await waitForTestSeam(cdpPort);

      // Seed a credential + active model through the same Pi RPC paths
      // SettingsView uses (required for sendPrompt to reach the mock LLM).
      await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          await window.__pidroidTest.setProviderApiKey(${JSON.stringify(PROVIDER)}, ${JSON.stringify(FAKE_KEY)});
        })()`,
      );
      await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          await window.__pidroidTest.sendSetModel(${JSON.stringify(PROVIDER)}, ${JSON.stringify(MODEL)});
        })()`,
      );

      // ── Turn 1: writes to cache ────────────────────────────────────────
      await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          await window.__pidroidTest.sendPrompt(${JSON.stringify("[MOCK_CACHE:0:10000:15000:0:primed]")});
        })()`,
      );
      await waitFor(
        cdpPort,
        async (p) => {
          const txt = (await evaluateInTarget(
            p,
            "page",
            "[...document.querySelectorAll('.msg-assistant')].at(-1)?.textContent ?? ''",
          )) as string;
          return txt.includes("primed") ? txt : undefined;
        },
        { timeoutMs: 30_000, pollMs: 500, label: "turn 1 assistant reply ('primed')" },
      );

      // ── Turn 2: reprocesses tokens instead of reading from cache ──────
      await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          await window.__pidroidTest.sendPrompt(${JSON.stringify("[MOCK_CACHE:0:25000:0:0:reprocessed]")});
        })()`,
      );
      await waitFor(
        cdpPort,
        async (p) => {
          const txt = (await evaluateInTarget(
            p,
            "page",
            "[...document.querySelectorAll('.msg-assistant')].at(-1)?.textContent ?? ''",
          )) as string;
          return txt.includes("reprocessed") ? txt : undefined;
        },
        { timeoutMs: 30_000, pollMs: 500, label: "turn 2 assistant reply ('reprocessed')" },
      );

      // ── On-device proof: the worker detector fired, the extension appended a
      // custom entry, the factory-gated surface materialized, and the A2UI
      // widget rendered the notice text — under the real WebView. The notice is
      // an A2UI-rendered Text line (no dedicated class), so scan the transcript
      // container's text for it. ──
      const noticeText = await waitFor(
        cdpPort,
        async (p) => {
          const txt = (await evaluateInTarget(
            p,
            "page",
            "(document.querySelector('.messages') ?? document.body)?.textContent ?? ''",
          )) as string;
          return /cache miss/i.test(txt) ? txt : undefined;
        },
        { timeoutMs: 20_000, pollMs: 300, label: "cache-miss notice (A2UI text) render" },
      );

      expect(noticeText).toMatch(/cache miss/i);
    },
    180_000,
  );
});
