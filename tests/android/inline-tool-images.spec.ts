// Android on-device verification for inline tool-returned images (Task 6).
//
// What this proves that unit/Playwright tests cannot:
//   The `test_image` tool (src/extensions-default/test-image-tool.ts,
//   registered only under PIDROID_TEST_SEAM) returns a tool result whose
//   content includes an `{ type: "image", data, mimeType }` part. The UI
//   (ToolCallBlock) renders that as an `<img src="data:image/png;base64,...">`
//   inside `.msg-tool-call`. Playwright's mocked-Tauri-IPC browser environment
//   already confirms the DOM wiring (tests/e2e/inline-tool-images.spec.ts),
//   but it cannot confirm that a base64 `data:` image URL actually DECODES
//   under PiDroid's real CSP inside the Android WebView — that is a genuine
//   on-device-only risk (a `img-src` directive too strict for `data:` would
//   pass every mocked test and still fail on a real device). This spec drives
//   the real app (real WebView, real CSP, real mock-LLM tool-call plumbing)
//   and checks `img.complete && img.naturalWidth > 0`, which is only true if
//   the browser actually decoded the pixel data.
//
// Requires a real Android emulator/device attached via `adb` — see
// AGENTS.md's "Android verification is mandatory for worker-side changes".
// This file cannot be exercised in an environment without an Android SDK;
// it is intended to be run later via `npm run test:android` (or the
// targeted subset) wherever an emulator is available.
//
// Boot sequence mirrors javascript.spec.ts's bootApp() (force-stop, clear
// app data, deny SYSTEM_ALERT_WINDOW to force the in-process worker path,
// start app, wait for the boot marker, forward CDP, wait for the test seam
// to be wired, inject a fake provider credential). The credential is
// required: without one, sendPrompt() never reaches the mocked LLM (see
// javascript.spec.ts's bootApp() doc comment and session-resume.spec.ts's
// setProviderApiKey call).
//
// The prompt is driven via window.__pidroidTest.sendPrompt(...), the same
// test-seam entry point session-resume.spec.ts uses to submit a real prompt
// — not a bypass, since ChatView routes through the identical Pi RPC `prompt`
// command. Per javascript.spec.ts's SC2 doc comment, the mock LLM's
// MOCK_TOOL_USE sentinel is single-use per conversation; a single test in a
// fresh boot/session does not need the "start new session" dance those specs
// use between repeated sentinels.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  awaitInitialCdpSocket,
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

// Boot the app into a known-ready state with a provider credential injected.
// Identical sequence to javascript.spec.ts's bootApp() — see that file's doc
// comment for why each step is required (SYSTEM_ALERT_WINDOW denial forces
// the in-process worker path; the credential is required for sendPrompt to
// ever reach the mocked LLM).
async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  await awaitInitialCdpSocket();
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );
  const cdpPort = await waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 10_000, pollMs: 500, label: "WebView CDP socket (post-boot)" },
  );

  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(p, "page", SEAM_WIRED_EXPR)) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "test seam wired (sendPrompt routed to worker)" },
  );
  await evaluateInTarget(
    cdpPort,
    "page",
    `window.__pidroidTest.setProviderApiKey("anthropic", ${JSON.stringify(`sk-test-inline-img-${Date.now()}`)})`,
  );

  return cdpPort;
}

interface ToolImageInfo {
  src: string;
  decoded: boolean;
}

describe("inline tool images (Android)", () => {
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
    "renders a tool-returned image inline on-device, and the data: URL decodes under CSP",
    async () => {
      const cdpPort = await bootApp();

      // Drive the seam-gated test_image tool via the mock-LLM sentinel and
      // the real test-seam sendPrompt entry point (same production Pi RPC
      // `prompt` path ChatView uses — see session-resume.spec.ts).
      await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          await window.__pidroidTest.sendPrompt("[MOCK_TOOL_USE:test_image:{}]");
        })()`,
      );

      // Wait for the tool card, expand it if collapsed, then read back
      // whether the <img> actually decoded.
      const info = await waitFor(
        cdpPort,
        async (p) => {
          const json = (await evaluateInTarget(
            p,
            "page",
            `(() => {
              const card = document.querySelector('.msg-tool-call');
              if (!card) return JSON.stringify(null);
              let img = card.querySelector('img');
              if (!img) {
                const toggle = card.querySelector('button');
                if (toggle) toggle.click();
                img = card.querySelector('img');
              }
              if (!img) return JSON.stringify(null);
              return JSON.stringify({
                src: (img.getAttribute('src') || '').slice(0, 24),
                // naturalWidth > 0 proves the base64 data: URL actually
                // decoded in the WebView, not merely that the <img> exists.
                decoded: img.complete && img.naturalWidth > 0,
              });
            })()`,
          )) as string;
          const v = JSON.parse(json) as ToolImageInfo | null;
          return v ? v : undefined;
        },
        { timeoutMs: 20_000, pollMs: 300, label: "tool image render" },
      );

      expect(info.src).toBe("data:image/png;base64,");
      expect(info.decoded, "base64 data: image failed to decode in the Android WebView").toBe(true);
    },
    60_000,
  );
});
