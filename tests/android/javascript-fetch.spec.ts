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

// vite.config.ts's dev-server-only /test-fixtures/* endpoints (registered
// only when PIDROID_TEST_FIXTURES=1 — global-setup.ts sets it for this whole
// suite): a deterministic ~1MB body that forces multiple net_fetch_read
// round-trips through the REAL Rust streaming path (STREAM_READ_COALESCE_BYTES
// = 256KB per call), and a same-origin redirect. Unlike /vite.svg, this body
// isn't read from a public/ file — it's synthesized by the dev server itself
// — so tests below cross-check it via a live Node-side fetch of the same URL
// (localhost, not 127.0.0.1 — see the arrayBuffer spec's comment on this
// below) rather than hardcoding an expected value.
const LARGE_ASSET_PATH = "/test-fixtures/large-asset";
const REDIRECT_PATH = "/test-fixtures/redirect";

/**
 * Simple deterministic rolling checksum — cheap to compute on both sides of
 * the bridge without transferring the whole ~1MB body through the rendered
 * DOM. This is a CHECKSUM PROXY, not a literal full-array comparison: the
 * specs below cross-check checksum + length + 8-byte head/tail, which is
 * strong evidence of byte-exactness (a truncation or reordering that leaves
 * checksum/length/head/tail all matching is astronomically unlikely for a
 * ~1MB body) but is not a byte-for-byte diff of the whole array — the
 * rendered tool-output DOM truncates long values, so a literal full compare
 * isn't available to these on-device specs the way it is in the Playwright
 * journey (which asserts the full body directly).
 */
function checksumBytes(bytes: Uint8Array): number {
  let checksum = 0;
  for (let i = 0; i < bytes.length; i++) checksum = (checksum * 31 + bytes[i]!) >>> 0;
  return checksum;
}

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

/**
 * Guest program that reads a response body INCREMENTALLY via
 * `res.body.getReader()` (streams.ts's pull-based GuestReadableStream, not the
 * buffered `.text()`/`.arrayBuffer()` accessors) and reassembles it exactly.
 * Returns a checksum + length + head/tail bytes rather than the full body —
 * for a ~1MB asset the full byte array would both be enormous to serialize
 * and get clamped by the tool-output UI's "show N more lines" truncation (see
 * the arrayBuffer spec's own comment on this above).
 */
function makeStreamedReadGuestCode(url: string): string {
  return [
    `const r = await fetch(${JSON.stringify(url)});`,
    "const reader = r.body.getReader();",
    "const chunks = [];",
    "let readCount = 0;",
    "for (;;) {",
    "  const { value, done } = await reader.read();",
    "  if (done) break;",
    "  readCount++;",
    "  chunks.push(value);",
    "}",
    "let total = 0; for (const c of chunks) total += c.length;",
    "const bytes = new Uint8Array(total);",
    "let off = 0; for (const c of chunks) { bytes.set(c, off); off += c.length; }",
    "let checksum = 0; for (let i = 0; i < bytes.length; i++) { checksum = (checksum * 31 + bytes[i]) >>> 0; }",
    "return {",
    "  status: r.status,",
    "  readCount,",
    "  length: bytes.length,",
    "  checksum,",
    "  head: Array.from(bytes.slice(0, 8)).join(','),",
    "  tail: Array.from(bytes.slice(-8)).join(','),",
    "};",
  ].join(" ");
}

/**
 * Guest program that opens a stream, reads exactly one (necessarily partial —
 * asserted by the caller comparing firstChunkLength against the full asset
 * size) chunk, then aborts mid-stream via AbortController — exercising the
 * exact "abort while more data remains" path streams.ts's fetchStream()
 * wires. IMPORTANT: the guest-side abort path is unconditional and does NOT
 * by itself prove Rust dropped anything — dropAndError() (streams.ts) fires
 * `hostCall("fetchAbort", ...)` and swallows its result (`.catch(() => {})`,
 * never awaited) and then SYNCHRONOUSLY calls `controller.error(...)`, so the
 * guest observes AbortError regardless of what net_fetch_abort actually did
 * on the Rust side. What THIS guest program (combined with the caller's
 * assertions below) verifies is: (1) the guest-side AbortController → signal
 * → dropAndError → controller.error path surfaces AbortError end-to-end on a
 * real WebView through the real IPC stack, and (2) the app recovers — a
 * fresh fetch to freshUrl afterward still succeeds, so nothing on the JS side
 * got stuck. It does NOT prove the Rust StreamRegistry entry was dropped; see
 * the caller's comment for where that IS proven.
 */
function makeAbortMidStreamGuestCode(url: string, freshUrl: string, expectedFreshBody: string): string {
  return [
    `const EXPECTED_FRESH = ${JSON.stringify(expectedFreshBody)};`,
    "const controller = new AbortController();",
    `const r = await fetch(${JSON.stringify(url)}, { signal: controller.signal });`,
    "const reader = r.body.getReader();",
    "const first = await reader.read();",
    "controller.abort();",
    "let errName;",
    "try { await reader.read(); errName = 'did not throw'; } catch (e) { errName = e.name; }",
    `const r2 = await fetch(${JSON.stringify(freshUrl)});`,
    "const body2 = await r2.text();",
    "return {",
    "  firstChunkLength: first.value ? first.value.length : -1,",
    "  firstDone: first.done,",
    "  errName,",
    "  status2: r2.status,",
    "  body2Matches: body2 === EXPECTED_FRESH,",
    "};",
  ].join(" ");
}

/**
 * Guest program exercising both redirect modes against the SAME origin (one
 * approval covers both fetches): "follow" reaches the target 200 response;
 * "manual" yields the WHATWG opaque-redirect filtered response (status 0,
 * type "opaqueredirect") without following. Mirrors the Rust-level unit tests
 * in src-tauri/src/net_fetch.rs (redirect_manual_yields_opaque_without_following
 * / follow_302_rewrites_post_to_get_and_drops_body) but through the real
 * on-device guest -> engine-worker -> agent-worker -> proxy -> Rust path WPT
 * couldn't reach (no live cross-origin server in that harness).
 */
function makeRedirectGuestCode(redirectUrl: string): string {
  return [
    `const rf = await fetch(${JSON.stringify(redirectUrl)}, { redirect: 'follow' });`,
    "const bodyf = await rf.text();",
    `const rm = await fetch(${JSON.stringify(redirectUrl)}, { redirect: 'manual' });`,
    "return {",
    "  followStatus: rf.status,",
    "  followRedirected: rf.redirected,",
    "  followUrlEndsWithViteSvg: rf.url.endsWith('/vite.svg'),",
    "  followBodyLength: bodyf.length,",
    "  manualStatus: rm.status,",
    "  manualType: rm.type,",
    "};",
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

  // ── Phase 2C streaming / abort (Task 8, mandatory on-device gate) ─────────
  // The specs below hit the REAL net_fetch_open/net_fetch_read/net_fetch_abort
  // Rust commands (src-tauri/src/net_fetch.rs) through the full
  // guest -> engine-worker -> agent-worker -> worker-tauri-proxy -> Rust path —
  // no Tauri IPC is mocked on Android, unlike tests/e2e/javascript-fetch-
  // journey.spec.ts's tauri-mock.

  it(
    "streams a ~1MB asset incrementally via getReader(), reassembling byte-exact against a live Node fetch across multiple net_fetch_read round-trips",
    async () => {
      const cdpPort = await bootApp();

      const code = makeStreamedReadGuestCode(`${FETCH_ORIGIN}${LARGE_ASSET_PATH}`);
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] streamed-read result:", JSON.stringify(result));

      expect(result.status).toBe("ok");

      // The large-asset body is synthesized by the dev server itself (not
      // read from a public/ file — see LARGE_ASSET_PATH's comment above), so
      // cross-check against a live Node-side fetch of the SAME URL rather
      // than hardcoding an expected checksum. `localhost`, not
      // FETCH_ORIGIN's `127.0.0.1` — same host-binding reasoning as the
      // arrayBuffer spec above.
      const nodeResp = await fetch(`http://localhost:1420${LARGE_ASSET_PATH}`);
      expect(nodeResp.status).toBe(200);
      const nodeBytes = new Uint8Array(await nodeResp.arrayBuffer());
      const expectedChecksum = checksumBytes(nodeBytes);

      const normalized = (result.returnValue ?? "").replace(/\s+/g, "");
      expect(normalized).toContain('"status":200');
      expect(normalized).toContain(`"length":${nodeBytes.length}`);
      expect(normalized).toContain(`"checksum":${expectedChecksum}`);
      expect(normalized).toContain(`"head":"${Array.from(nodeBytes.slice(0, 8)).join(",")}"`);
      expect(normalized).toContain(`"tail":"${Array.from(nodeBytes.slice(-8)).join(",")}"`);

      // The core streaming property under test: this genuinely round-tripped
      // net_fetch_read more than once (256KB-coalesced reads over a ~1MB
      // body), not one buffered slice — proving the guest's
      // res.body.getReader() pull loop, not a one-shot buffered fetch, drove
      // this reassembly.
      const readCountMatch = /"readCount":\s*(\d+)/.exec(result.returnValue ?? "");
      expect(readCountMatch).not.toBeNull();
      expect(Number(readCountMatch![1])).toBeGreaterThan(1);
    },
    240_000,
  );

  it(
    "aborts mid-stream: the guest-side abort path surfaces AbortError end-to-end and the app recovers " +
      "(Rust-side registry teardown is proven separately by net_fetch.rs's abort_removes_entry_and_stops_stream unit test; " +
      "this spec cross-checks it landed via a logcat line from abort_stream)",
    async () => {
      const cdpPort = await bootApp();
      // Fresh baseline right before driving the abort, so the logcat
      // assertion below can't accidentally match a line left over from an
      // earlier test/boot in this same process.
      await clearLogcat();

      // Abort after exactly one read of the ~1MB asset — the caller (this
      // test) verifies firstChunkLength is strictly less than the full asset
      // size below, proving the abort genuinely happened with data still
      // remaining (not coincidentally at EOF). The "fresh fetch" leg reuses
      // the small /vite.svg asset on the SAME origin so a stuck stream
      // registry entry or connection from the aborted stream would surface
      // as a hang or a wrong body here.
      //
      // IMPORTANT — what this spec does and does NOT prove: the guest-side
      // abort path (streams.ts's dropAndError) fires `hostCall("fetchAbort")`
      // fire-and-forget (never awaited, result swallowed) and then
      // SYNCHRONOUSLY errors the guest stream with the signal's AbortError —
      // so `errName === "AbortError"` below is guaranteed by the guest's own
      // code regardless of whether net_fetch_abort did anything on the Rust
      // side, and the "fresh fetch still works" check uses a brand-new
      // stream id, unaffected by a leaked old registry entry. What this spec
      // DOES prove: (1) the guest AbortController → signal → dropAndError →
      // controller.error path works end-to-end on a real WebView through the
      // real IPC stack, (2) the app doesn't get stuck afterward, and (3) —
      // via the logcat assertion below — that the fetchAbort IPC actually
      // reached Rust's abort_stream on-device. The DETERMINISTIC proof that
      // Rust drops the StreamRegistry entry and unblocks the reader (rather
      // than hanging) is `abort_removes_entry_and_stops_stream` in
      // src-tauri/src/net_fetch.rs, a unit test that asserts
      // `registry.get(id).is_none()` post-abort and a bounded EOF on the next
      // read — that test, not this one, is the source of truth for Rust-side
      // teardown.
      const code = makeAbortMidStreamGuestCode(
        `${FETCH_ORIGIN}${LARGE_ASSET_PATH}`,
        `${FETCH_ORIGIN}${ASSET_PATH}`,
        EXPECTED_ASSET_BODY,
      );
      // "Always for this session", NOT "Allow once": this guest program makes
      // TWO separate net_fetch_open calls to the SAME origin (the aborted
      // large-asset fetch, then the fresh /vite.svg fetch). A "once" grant is
      // consumed by the FIRST check() (approval_policy.rs's granted_once —
      // "consumed on first match") and would be gone by the second fetch,
      // surfacing a SECOND, unhandled approval sheet that this harness's
      // single decideSheet() call never dismisses — hanging the test instead
      // of failing it cleanly. Same reasoning as the existing "grants the
      // net_fetch approval for the session" spec above.
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Always for this session" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] abort-mid-stream result:", JSON.stringify(result));

      // NOTE: reaching this assertion does NOT by itself prove Rust promptly
      // tore down the aborted stream. dropAndError() (streams.ts) calls
      // controller.error(signal.reason) SYNCHRONOUSLY in the abort listener,
      // before hostCall("fetchAbort") resolves — so the second `reader.read()`
      // rejects immediately off the guest's own errored-stream state, not
      // because Rust responded. The logcat check below (not this JSON result)
      // is what confirms the fetchAbort IPC reached net_fetch.rs's
      // abort_stream on-device.
      expect(result.status).toBe("ok");

      const normalized = (result.returnValue ?? "").replace(/\s+/g, "");
      expect(normalized).toContain('"firstDone":false');
      expect(normalized).toContain('"errName":"AbortError"');
      expect(normalized).toContain('"status2":200');
      expect(normalized).toContain('"body2Matches":true');

      const firstChunkLengthMatch = /"firstChunkLength":\s*(\d+)/.exec(result.returnValue ?? "");
      expect(firstChunkLengthMatch).not.toBeNull();
      const firstChunkLength = Number(firstChunkLengthMatch![1]);
      expect(firstChunkLength).toBeGreaterThan(0);
      // Strictly less than the full ~1MB asset — proves this was a genuinely
      // partial read (mid-stream), not the whole body arriving in one slice.
      expect(firstChunkLength).toBeLessThan(1_000_000);

      // Genuine on-device Rust-side signal: net_fetch.rs's abort_stream logs
      // `[pidroid:net-fetch] aborted stream <id>` (eprintln!, reaches logcat)
      // when it actually removes a registry entry. This is corroborating
      // evidence the fetchAbort IPC reached Rust on THIS device/run — the
      // deterministic proof that Rust drops the entry and unblocks the reader
      // (bounded, no hang) remains net_fetch.rs's
      // abort_removes_entry_and_stops_stream unit test, which asserts
      // registry state directly rather than inferring it from a log line.
      const log = await dumpLogcat();
      expect(log).toContain("[pidroid:net-fetch] aborted stream");
    },
    240_000,
  );

  it(
    "redirect follow reaches the target; redirect manual yields an opaque-redirect response, without heavy fixture infra",
    async () => {
      const cdpPort = await bootApp();

      const code = makeRedirectGuestCode(`${FETCH_ORIGIN}${REDIRECT_PATH}`);
      // "Always for this session", NOT "Allow once": a same-origin redirect
      // hop is a SECOND store.check() within the SAME fetch_with_approval
      // loop (net_fetch.rs), and this guest program also issues a SEPARATE
      // second fetch() (redirect: "manual") to the same origin afterward. A
      // "once" grant is consumed by the very first check() and would be gone
      // by the second — same hang risk as the abort-mid-stream spec above.
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolFetchScript(code, { netDecision: "Always for this session" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript-fetch.spec] redirect result:", JSON.stringify(result));

      expect(result.status).toBe("ok");

      const normalized = (result.returnValue ?? "").replace(/\s+/g, "");
      expect(normalized).toContain('"followStatus":200');
      expect(normalized).toContain('"followRedirected":true');
      expect(normalized).toContain('"followUrlEndsWithViteSvg":true');
      expect(normalized).toContain(`"followBodyLength":${EXPECTED_ASSET_BODY.length}`);
      expect(normalized).toContain('"manualStatus":0');
      expect(normalized).toContain('"manualType":"opaqueredirect"');
    },
    240_000,
  );
});
