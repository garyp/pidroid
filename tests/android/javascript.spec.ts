// javascript-tool-phase-1 Android verification (Task 8, mandatory per
// AGENTS.md — this feature is exactly the WASM/CSP/worker-spawn shape that
// has diverged between unit and Android before).
//
// Run and confirmed green against a real emulator — see the plan's
// Completion Summary (docs/superpowers/plans/2026-07-14-javascript-tool-phase-1.md)
// for the full verification record and the two real bugs this surfaced
// (both fixed): a missing provider credential blocking the mocked LLM, and
// the mock LLM's MOCK_TOOL_USE sentinel being single-use per conversation.
//
// Covers:
//   SC1 — transform round-trip (seed via invokeWrite, verify via invokeRead)
//   SC2 — while(true) kill at the deadline + next-call recovery
//   SC4 — memory bound (real WebView memory behavior is the point)
//   SC5 — capability sandbox probes + dangerous-path write -> NeedsApproval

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
import { makeSendJsToolScript, SEAM_WIRED_EXPR, START_NEW_SESSION_SCRIPT } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// Boot the app into a known-ready state. Each step matters: SYSTEM_ALERT_WINDOW
// denial forces the in-process worker path (the service relay doesn't yet
// handle all Pi RPC commands end-to-end); the boot-marker wait blocks until the
// agent worker has finished booting; the post-boot CDP re-forward reacquires the
// devtools socket, which WebView can briefly drop right after boot.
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

  // A fake credential is REQUIRED for sendPrompt (and, transitively, a real
  // prompt submitted through the editor) to ever reach the mocked LLM — see
  // session-resume.spec.ts's setProviderApiKey call. Without one, the agent
  // loop blocks upstream of llm-fetch and the UI shows "agent is thinking…"
  // forever, never emitting the mock's canned tool_use stream. Found by
  // comparing this spec's stuck "thinking" state against session-resume.spec.ts,
  // the one existing Android spec that submits a real (non-slash) prompt.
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
    `window.__pidroidTest.setProviderApiKey("anthropic", ${JSON.stringify(`sk-test-js-tool-${Date.now()}`)})`,
  );

  return cdpPort;
}

async function invokeRead(cdpPort: number, path: string): Promise<string> {
  return (await evaluateInTarget(
    cdpPort,
    "page",
    `window.__pidroidTest.invokeRead(${JSON.stringify(path)})`,
  )) as string;
}

async function invokeWrite(cdpPort: number, path: string, content: string): Promise<void> {
  await evaluateInTarget(
    cdpPort,
    "page",
    `window.__pidroidTest.invokeWrite(${JSON.stringify(path)}, ${JSON.stringify(content)})`,
  );
}

interface JsToolRunResult {
  status: "ok" | "error" | null;
  output: string | null;
  stdout: string | null;
  stderr: string | null;
  returnValue: string | null;
}

describe("javascript tool (Android)", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  // ── SC1 ────────────────────────────────────────────────────────────────
  it(
    "SC1: reads a seeded file, transforms it, writes the result, and returns a summary",
    async () => {
      const cdpPort = await bootApp();
      await invokeWrite(cdpPort, "/work/input.txt", "hello world");

      const code = [
        // readFile with no encoding returns Uint8Array (binary-bridge fs API);
        // this spec transforms text, so decode explicitly.
        "const input = await fs.readFile('/work/input.txt', 'utf8');",
        "const upper = input.toUpperCase();",
        "await fs.writeFile('/work/output.txt', upper);",
        "console.log('transformed ' + input.length + ' chars');",
        "return upper;",
      ].join(" ");

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript(code, { decision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] SC1 result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      // stdout, stderr, and the return value are surfaced as distinct sections.
      expect(result.stdout ?? "").toContain("transformed 11 chars");
      expect(result.returnValue ?? "").toContain("HELLO WORLD");

      const written = await invokeRead(cdpPort, "/work/output.txt");
      expect(written).toBe("HELLO WORLD");
    },
    240_000,
  );

  // ── SC2 ────────────────────────────────────────────────────────────────
  it(
    "SC2: while(true) is killed at the deadline, and the next call recovers",
    async () => {
      const cdpPort = await bootApp();

      const start = Date.now();
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript("while (true) {}", { timeout: 2000, decision: "Allow once" }),
      )) as string;
      const elapsed = Date.now() - start;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] SC2 kill result:", JSON.stringify(result), "elapsed ms:", elapsed);

      expect(result.status).toBe("error");
      // Watchdog grace (5s) on top of the 2s deadline — generous upper bound
      // to absorb on-device scheduling variance without being meaningless.
      expect(elapsed).toBeLessThan(30_000);

      // Next call on the same agent must succeed — proves respawn. A new
      // session is required first: the mock LLM's sentinel is single-use per
      // conversation (see START_NEW_SESSION_SCRIPT's doc comment) — the
      // underlying JsEngineManager instance is unaffected by this, since it's
      // keyed by cwd, not session id.
      await evaluateInTarget(cdpPort, "page", START_NEW_SESSION_SCRIPT);
      const rawRecovery = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript("return 42;", { decision: "Allow once" }),
      )) as string;
      const recovery = JSON.parse(rawRecovery) as JsToolRunResult;
      console.log("[javascript.spec] SC2 recovery result:", JSON.stringify(recovery));
      expect(recovery.status).toBe("ok");
      expect(recovery.returnValue ?? "").toContain("42");
    },
    240_000,
  );

  // ── SC4 ────────────────────────────────────────────────────────────────
  it(
    "SC4: an unbounded array-growth loop is terminated, and the app stays alive",
    async () => {
      const cdpPort = await bootApp();

      const code = `
        const arrs = [];
        while (true) {
          arrs.push(new Array(1000000).fill("x"));
        }
      `;
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript(code, { timeout: 20_000, decision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] SC4 result:", JSON.stringify(result));

      // The invariant is that a runaway allocation loop is TERMINATED (and,
      // below, that the app survives it) — not the specific terminus. On the
      // Node unit layer QuickJS's 64 MB setMemoryLimit throws a catchable OOM
      // and the engine reports a memory error (asserted in
      // tests/js-engine-quickjs.test.ts). On the real Android WebView the
      // QuickJS-WASM build does not always surface that soft limit before the
      // underlying WASM allocation wedges the engine worker; when it wedges,
      // JsEngineManager's watchdog hard-kills the worker and reports a timeout
      // terminus ("...the engine did not respond") instead. Both are valid
      // terminations of the memory bomb, so accept either here rather than
      // pinning to the memory-error wording, which was flaking the nightly.
      expect(result.status).toBe("error");
      expect((result.output ?? "").toLowerCase()).toMatch(
        /memory|did not respond|timed out|timeout|exceeded/,
      );

      // App/agent worker must still be alive — next call succeeds. New
      // session first — see the SC2 comment on START_NEW_SESSION_SCRIPT.
      await evaluateInTarget(cdpPort, "page", START_NEW_SESSION_SCRIPT);
      const rawRecovery = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript("return 1;", { decision: "Allow once" }),
      )) as string;
      const recovery = JSON.parse(rawRecovery) as JsToolRunResult;
      expect(recovery.status).toBe("ok");
    },
    240_000,
  );

  // ── SC5 ────────────────────────────────────────────────────────────────
  it(
    "SC5: capability sandbox probes (fetch present, WebAssembly/navigator/indexedDB absent)",
    async () => {
      const cdpPort = await bootApp();

      const code = `
        return JSON.stringify({
          fetch: typeof fetch,
          WebAssembly: typeof WebAssembly,
          navigator: typeof navigator,
          indexedDB: typeof indexedDB,
        });
      `;
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript(code, { decision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] SC5 sandbox result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      // The return-value section renders the JSON-stringified string, itself
      // JSON-stringified again by our completion-value serialization —
      // parse through both layers.
      const probe = JSON.parse(JSON.parse(result.returnValue ?? "null")) as Record<string, string>;
      expect(probe).toEqual({
        fetch: "function",
        WebAssembly: "undefined",
        navigator: "undefined",
        indexedDB: "undefined",
      });
    },
    240_000,
  );

  it(
    "SC5: a write to a dangerous path surfaces NeedsApproval in the tool result",
    async () => {
      const cdpPort = await bootApp();

      // extensions/*.ts is a real classify_dangerous path (docs/architecture/
      // security.md) requiring the write_extensions approval scope — unlike
      // the bundled read-only /assets/pi-coding-agent mount (a different,
      // unrelated rejection reason), this is the actual enforce_approval gate.
      const code = `
        try {
          await fs.writeFile('/extensions/evil.ts', 'x');
          return "did not throw";
        } catch (e) {
          return "caught: " + e.message;
        }
      `;
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript(code, { decision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] SC5 dangerous-path result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      // The guest caught the NeedsApproval error and returned it as a string,
      // so it lands in the return-value section.
      expect(result.returnValue ?? "").toMatch(/NeedsApproval/);
    },
    240_000,
  );

  // ── Streaming ────────────────────────────────────────────────────────────
  it(
    "streams console output to distinct stdout/stderr sections",
    async () => {
      const cdpPort = await bootApp();

      const code = [
        "console.log('hello from stdout');",
        "console.error('hello from stderr');",
        "return 'done';",
      ].join(" ");
      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript(code, { decision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] streaming result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      expect(result.stdout ?? "").toContain("hello from stdout");
      expect(result.stderr ?? "").toContain("hello from stderr");
      expect(result.returnValue ?? "").toContain("done");
      // The channels stay separate — stdout must not carry stderr's text.
      expect(result.stdout ?? "").not.toContain("hello from stderr");
    },
    240_000,
  );

  // ── Binary fs round-trip (Task 10) ──────────────────────────────────────
  // Hop 3 / the raw Tauri IPC body transport only truly exercises on a real
  // device (design § 6) — this mirrors the browser E2E "binary fs round-trip"
  // spec (tests/e2e/javascript-tool.spec.ts) but drives the real Rust-side
  // fs_bridge, not the Playwright tauri-mock.
  it(
    "binary fs round-trip: writeFile/readFile preserve raw bytes and UTF-8 text exactly",
    async () => {
      const cdpPort = await bootApp();

      const code = [
        "const src = new Uint8Array([0, 255, 254, 128, 1, 0, 7, 66]);",
        "await fs.writeFile('/work/android-bin.dat', src);",
        "const back = await fs.readFile('/work/android-bin.dat');",
        "const text = 'héllo ✓';",
        "await fs.writeFile('/work/android-txt.txt', text);",
        "const textBack = await fs.readFile('/work/android-txt.txt', 'utf8');",
        "return { bytes: Array.from(back), textOk: textBack === text };",
      ].join(" ");

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendJsToolScript(code, { decision: "Allow once" }),
      )) as string;
      const result = JSON.parse(rawResult) as JsToolRunResult;
      console.log("[javascript.spec] binary fs round-trip result:", JSON.stringify(result));

      expect(result.status).toBe("ok");
      // The return value is JSON.stringify(value, null, 2) (see
      // serializeCompletionValue in quickjs-engine.ts) — pretty-printed, so
      // array elements land on their own line. Strip whitespace before
      // matching so the byte-array and boolean checks are formatting-agnostic,
      // same trick SC5 above uses via double-JSON.parse for its own shape.
      const normalized = (result.returnValue ?? "").replace(/\s+/g, "");
      expect(normalized).toContain("[0,255,254,128,1,0,7,66]");
      expect(normalized).toContain('"textOk":true');
    },
    240_000,
  );
});
