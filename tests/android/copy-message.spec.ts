// On-device verification for the copy-message feature (spec:
// docs/superpowers/specs/2026-07-20-copy-message.md). The primary platform
// risk is that navigator.clipboard.writeText may be gated by the Android
// WebView's CSP/permission model — a gap that unit and Playwright tests
// cannot surface. This spec drives a real prompt + copy through the on-device
// WebView over CDP and confirms the clipboard actually receives the text.
//
// Requires a running emulator/device (like every tests/android/*.spec.ts).
import { beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";

let cdpPort = 0;

// A clean app boot has no credential/model; seed these so the real Send button
// can drive the mock LLM (PIDROID_MOCK_LLM=1) to an echo reply. See beforeAll.
const PROVIDER = "anthropic";
const MODEL = "claude-haiku-4-5";
const FAKE_KEY = `sk-test-copy-message-${Date.now()}`;

describe("android copy message", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) throw new Error("No emulator/device attached");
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
      { timeoutMs: 30_000, label: "WebView CDP socket" },
    );
    await waitFor(
      cdpPort,
      async (p) => {
        const json = (await evaluateInTarget(
          p,
          "page",
          "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
        )) as string | undefined;
        return json && json !== "[]" ? JSON.parse(json) : undefined;
      },
      // Service-mode boot (WASM + Stronghold + SessionManager) can take a while.
      { timeoutMs: 60_000, label: "tab bar render" },
    );

    // A freshly-cleared app (clearAppData above) has no stored credential and no
    // active model, so a Send would never reach the mock LLM and no assistant
    // reply would render. Wait for the worker to be ready (test seam wired +
    // first session_switched received), then seed an API key + model through the
    // same Pi RPC paths SettingsView uses — mirroring session-resume.spec.ts.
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
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        await window.__pidroidTest.setProviderApiKey(${JSON.stringify(PROVIDER)}, ${JSON.stringify(FAKE_KEY)});
        await window.__pidroidTest.sendSetModel(${JSON.stringify(PROVIDER)}, ${JSON.stringify(MODEL)});
      })()`,
    );
  }, 90_000);

  it("writes an assistant message's text to the Android system clipboard", async () => {
    // Send a prompt via the real editor + Send button through the DOM.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(() => {
        const ta = document.querySelector('.editor textarea');
        const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
        setter.call(ta, 'android copy check');
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        [...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Send').click();
        return 'sent';
      })()`,
    );

    // Wait for the mock assistant reply to render.
    await waitFor(
      cdpPort,
      async (p) => {
        const txt = (await evaluateInTarget(
          p,
          "page",
          "document.querySelector('.msg-assistant')?.textContent ?? ''",
        )) as string;
        return txt.includes("Hello! You said: android copy check") ? txt : undefined;
      },
      { timeoutMs: 20_000, label: "assistant reply render" },
    );

    // Click the assistant message's copy button and read the status + clipboard
    // back. readText() from the same WebView origin is the on-device proof the
    // system clipboard actually received the text.
    const result = (await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const host = [...document.querySelectorAll('.msg-actions-host')]
          .find(h => { const a = h.querySelector('.msg-assistant'); return a && a.textContent.includes('Hello! You said: android copy check'); });
        if (!host) return JSON.stringify({ error: 'no assistant msg-actions-host' });
        host.classList.add('revealed');
        const btn = host.querySelector('.copy-button');
        btn.click();
        // Let the copy promise settle.
        await new Promise(r => setTimeout(r, 300));
        const status = btn.getAttribute('data-copy-status');
        let readBack = null;
        try { readBack = await navigator.clipboard.readText(); } catch (e) { readBack = 'READ_FAILED:' + e; }
        return JSON.stringify({ status, readBack });
      })()`,
      // userGesture: transient activation so writeText/execCommand are permitted in the WebView
      { userGesture: true },
    )) as string;
    const parsed = JSON.parse(result) as { error?: string; status?: string; readBack?: string };
    if (parsed.error) throw new Error(parsed.error);
    // Primary assertion: writeText resolved → button shows "copied".
    // If this is "error", the WebView gated BOTH JS clipboard paths — escalate
    // to the Tauri copy_to_clipboard contingency noted in useCopyToClipboard.ts.
    expect(parsed.status, `copy status was '${parsed.status}', readBack=${parsed.readBack}`).toBe("copied");
    // Best-effort: if readText is permitted, it must echo the copied text.
    if (parsed.readBack && !parsed.readBack.startsWith("READ_FAILED")) {
      expect(parsed.readBack).toContain("Hello! You said: android copy check");
    }
  }, 60_000);
});
