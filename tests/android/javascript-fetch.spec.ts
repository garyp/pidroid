// javascript-tool guest fetch() Android verification (Task 9, mandatory per
// AGENTS.md — worker-side change touching src/agent/js-engine/net-host-api.ts
// and the real Tauri `net_fetch` command / reqwest IPC, which only the
// device layer exercises end-to-end).
//
// Mirrors tests/android/javascript.spec.ts's device lifecycle (bootApp: the
// force-stop + clear-data + boot-marker + credential-seed sequence) and its
// worker test-seam driving mechanism (submit a [MOCK_TOOL_USE:javascript:...]
// sentinel through the real chat editor, poll the resulting .msg-tool-call
// block). See tests/android/fixtures/page-scripts.ts's makeSendJsToolScript
// doc comment for why the editor path is used over window.__pidroidTest
// helpers.
//
// Unlike javascript.spec.ts's specs, a guest program that calls fetch()
// crosses a SECOND approval gate mid-run: the net_fetch per-origin
// platform-approval sheet (src/agent/pi-rpc-server.ts's withApproval,
// surfaced via ExtensionUIHost's "request_platform_approval" case). Both
// gates render through the same <ApprovalSheet role="dialog"
// class="approval-sheet"> component (see src/ui/ApprovalSheet.tsx), so this
// spec's driving script (makeSendJsToolFetchScript, added alongside this
// file in tests/android/fixtures/page-scripts.ts) tells them apart by their
// title text ("Approve tool call" vs "Permission required") — the same
// distinction tests/e2e/javascript-fetch-journey.spec.ts uses at the
// Playwright layer.
//
// The fetch target is a loopback URL the test controls: global-setup.ts
// already runs `adb reverse tcp:1420 tcp:1420` so the emulator's WebView (and
// therefore the Rust-side reqwest client making the real network call) can
// reach the host's Vite dev server. We fetch /vite.svg — a real static asset
// Vite serves as-is from public/ at the server root — so the response body is
// deterministic and known ahead of time (read from disk at test-setup time,
// not hardcoded, so it can never drift from the actual file). This makes the
// whole round trip hermetic: no external network access is needed for either
// the WebView or the emulator's host-side reqwest call.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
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
import { makeSendJsToolFetchScript, SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// The loopback origin global-setup.ts's `adb reverse tcp:1420 tcp:1420`
// exposes inside the emulator's WebView (and, for the Rust-side reqwest
// call this spec's guest fetch() ultimately drives, on the emulator's own
// network namespace via the same reverse-forward — adb reverse tunnels
// through the ADB host connection itself, not through the WebView).
const FETCH_ORIGIN = "http://127.0.0.1:1420";
const ASSET_PATH = "/vite.svg";

// Read the exact bytes Vite will serve for /vite.svg — this is the actual
// public/ file on disk, so the expected body can never drift out of sync
// with what the dev server returns.
const EXPECTED_ASSET_BODY = readFileSync(resolve(__dirname, "../../public/vite.svg"), "utf-8");

// Mirrors javascript.spec.ts's bootApp() — see that file for the detailed
// rationale of each step (SYSTEM_ALERT_WINDOW denial forces the in-process
// worker path; the boot-marker wait; the post-boot CDP re-forward; the fake
// credential seed required before the mock LLM will emit a tool_use stream).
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
    `window.__pidroidTest.setProviderApiKey("anthropic", ${JSON.stringify(`sk-test-js-fetch-${Date.now()}`)})`,
  );

  return cdpPort;
}

interface JsToolRunResult {
  status: "ok" | "error" | null;
  output: string | null;
  stdout: string | null;
  stderr: string | null;
  returnValue: string | null;
}

/**
 * Build the guest program's source. The expected body is embedded as a JS
 * string literal (via JSON.stringify at build time, on the Node side) rather
 * than asserted against the rendered DOM afterwards — the DOM's
 * .tool-returnvalue text is JSON-escaped for display, which would make a raw
 * substring match brittle. Comparing equality inside the guest and returning
 * only booleans/lengths keeps the assertion robust regardless of rendering.
 */
function makeFetchGuestCode(url: string, expectedBody: string): string {
  return [
    `const EXPECTED = ${JSON.stringify(expectedBody)};`,
    `const r = await fetch(${JSON.stringify(url)});`,
    "const body = await r.text();",
    "return { status: r.status, ok: r.ok, bodyMatches: body === EXPECTED, bodyLength: body.length };",
  ].join(" ");
}

describe("javascript tool: guest fetch() (Android)", () => {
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
    "fetches a loopback asset through both approval gates and returns status 200 with the exact body",
    async () => {
      const cdpPort = await bootApp();

      const code = makeFetchGuestCode(`${FETCH_ORIGIN}${ASSET_PATH}`, EXPECTED_ASSET_BODY);
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      expect(result.returnValue ?? "").toContain('"status": 200');
      expect(result.returnValue ?? "").toContain('"ok": true');
      expect(result.returnValue ?? "").toContain('"bodyMatches": true');
      expect(result.returnValue ?? "").toContain(`"bodyLength": ${EXPECTED_ASSET_BODY.length}`);
    },
    240_000,
  );

  it(
    "grants the net_fetch approval for the session, so a second fetch to the same origin does not re-prompt",
    async () => {
      const cdpPort = await bootApp();

      const code = [
        `const EXPECTED = ${JSON.stringify(EXPECTED_ASSET_BODY)};`,
        `const r1 = await fetch(${JSON.stringify(`${FETCH_ORIGIN}${ASSET_PATH}`)});`,
        "const body1 = await r1.text();",
        // Second fetch to the SAME origin (different known asset) inside the
        // same guest program — proves the "Always for this session" grant is
        // remembered. If it weren't, this call would hang waiting on a
        // second net_fetch approval sheet nobody interacts with, and the
        // overall tool-call would time out at the 90s poll deadline instead
        // of completing.
        `const r2 = await fetch(${JSON.stringify(`${FETCH_ORIGIN}/tauri.svg`)});`,
        "const body2 = await r2.text();",
        "return { status1: r1.status, status2: r2.status, body1Matches: body1 === EXPECTED, body2Length: body2.length };",
      ].join(" ");
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Always for this session" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] session-grant result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      expect(result.returnValue ?? "").toContain('"status1": 200');
      expect(result.returnValue ?? "").toContain('"status2": 200');
      expect(result.returnValue ?? "").toContain('"body1Matches": true');
    },
    240_000,
  );

  it(
    "denying the net_fetch approval surfaces a TypeError to the guest",
    async () => {
      const cdpPort = await bootApp();

      const code = [
        "let outcome;",
        "try {",
        `  await fetch(${JSON.stringify(`${FETCH_ORIGIN}${ASSET_PATH}`)});`,
        "  outcome = 'did not throw';",
        "} catch (e) {",
        "  outcome = e.name;",
        "}",
        "return outcome;",
      ].join(" ");
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Deny" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] deny result:", JSON.stringify(result));

      // The guest caught the fetch failure and returned e.name — the tool
      // run itself succeeds (status "ok"), with "TypeError" landing in the
      // return-value section (WHATWG fetch() rejection contract), matching
      // tests/e2e/javascript-fetch-journey.spec.ts's deny journey.
      expect(result.status).toBe("ok");
      expect(result.returnValue ?? "").toContain("TypeError");
    },
    240_000,
  );

  // ── Binary fetch body (Task 10) ──────────────────────────────────────────
  // Hop 3 / ipc::Response-as-ArrayBuffer only truly exercises on a real
  // device (design § 6): the guest reads the response via arrayBuffer()
  // rather than text(), and the expected bytes come from a live Node-side
  // fetch of the same URL (not a file read) so this proves byte-exactness
  // across the whole real stack — guest -> engine worker -> agent worker ->
  // worker-tauri-proxy -> Rust net_fetch (reqwest) -> back — end to end,
  // rather than just against a static fixture on disk.
  it(
    "guest fetch() with arrayBuffer() preserves exact bytes over the real net_fetch bridge",
    async () => {
      const cdpPort = await bootApp();

      const code = [
        `const r = await fetch(${JSON.stringify(`${FETCH_ORIGIN}${ASSET_PATH}`)});`,
        "const buf = await r.arrayBuffer();",
        "const bytes = new Uint8Array(buf);",
        // head as a joined string, not an array: the harness reads the
        // RENDERED tool result, and the UI clamps long pretty-printed values
        // ("▼ show N more lines") — a 16-element array pretty-prints past the
        // clamp and truncates the text this spec asserts on.
        "return { status: r.status, len: bytes.length, head: Array.from(bytes.slice(0, 16)).join(',') };",
      ].join(" ");
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] arrayBuffer result:", JSON.stringify(result));

      expect(result.status).toBe("ok");

      // Cross-check against a real Node-side fetch of the same URL — the
      // host process talking directly to the same Vite dev server the
      // emulator reaches via adb reverse. A mismatch here would mean the
      // guest -> engine-worker -> agent-worker -> proxy -> Tauri -> reqwest
      // chain corrupted bytes somewhere, not that an expected value went
      // stale (unlike EXPECTED_ASSET_BODY above, nothing here is read from
      // disk ahead of time).
      // `localhost`, not FETCH_ORIGIN's `127.0.0.1`: the guest URL must be the
      // device-side loopback that adb reverse forwards, but on the HOST Vite
      // may be bound to ::1 only (global-setup's own waitForServer also uses
      // localhost), so 127.0.0.1 can be ECONNREFUSED here.
      const nodeResp = await fetch(`http://localhost:1420${ASSET_PATH}`);
      expect(nodeResp.status).toBe(200);
      const nodeBytes = new Uint8Array(await nodeResp.arrayBuffer());

      // The return value is JSON.stringify(value, null, 2) — pretty-printed,
      // so array elements land on their own line. Strip whitespace before
      // matching so the byte-array checks are formatting-agnostic (mirrors
      // javascript.spec.ts's binary fs round-trip spec).
      const normalized = (result.returnValue ?? "").replace(/\s+/g, "");
      expect(normalized).toContain('"status":200');
      expect(normalized).toContain(`"len":${nodeBytes.length}`);
      expect(normalized).toContain(`"head":"${Array.from(nodeBytes.slice(0, 16)).join(",")}"`);
    },
    240_000,
  );
});
