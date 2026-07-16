/**
 * Performance baseline script for Phase 6 Task 1.
 *
 * Run with: npx tsx tests/perf/baseline.ts
 *
 * Prerequisites:
 *   - A debug APK is already installed (npm run test:android:build && npm run test:android:install)
 *   - The Vite dev server is running with PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1
 *     (the script starts one if not already up, and tears it down at exit)
 *   - emulator-5554 is attached (adb devices shows it)
 *
 * Measures:
 *   1. Cold launch → reactRenderStart  (proxy for app-visible / first-paint-approaching)
 *   2. Cold launch → firstPaint        (rAF after React's first commit)
 *   3. Cold launch → workerReady       (first session_switched event ≈ agent boot complete)
 *   4. javascript `return 'hello world'` round-trip (first call; includes QuickJS cold-start)
 *   5. 100-message scroll dropped frames (PerformanceObserver longtask budget)
 *   6. 1000-message scroll dropped frames
 *
 * All timings are in milliseconds. Output goes to stdout as a markdown table,
 * which the caller pastes into docs/performance/baseline-2026-05.md.
 */

import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { existsSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import WebSocket from "ws";

const execP = promisify(execFile);

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

const VITE_PORT = 1420;
const PACKAGE = "app.pidroid";
const ACTIVITY = "app.pidroid.MainActivity";

function adbBin(): string {
  const fromEnv = process.env["ADB"];
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  const fromSdk = resolve(
    process.env["ANDROID_HOME"] ?? `${process.env["HOME"]}/Android/Sdk`,
    "platform-tools/adb",
  );
  return existsSync(fromSdk) ? fromSdk : "adb";
}

const ADB = adbBin();

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execP(ADB, args, { maxBuffer: 32 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Device info
// ---------------------------------------------------------------------------

async function getDeviceInfo(): Promise<{ version: string; model: string; sdk: string }> {
  const [version, model, sdk] = await Promise.all([
    adb("shell", "getprop", "ro.build.version.release"),
    adb("shell", "getprop", "ro.product.model"),
    adb("shell", "getprop", "ro.build.version.sdk"),
  ]);
  return {
    version: version.trim(),
    model: model.trim(),
    sdk: sdk.trim(),
  };
}

// ---------------------------------------------------------------------------
// App lifecycle
// ---------------------------------------------------------------------------

async function forceStopAndClear(): Promise<void> {
  await adb("shell", "am", "force-stop", PACKAGE);
  await adb("shell", "pm", "clear", PACKAGE);
}

async function startApp(): Promise<void> {
  await adb("shell", "am", "start", "-n", `${PACKAGE}/${ACTIVITY}`);
}

// ---------------------------------------------------------------------------
// CDP helpers
// ---------------------------------------------------------------------------

interface CdpTarget {
  id: string;
  type: "page" | "worker";
  title: string;
  url: string;
  webSocketDebuggerUrl: string;
}

async function forwardCdp(): Promise<number> {
  const unixList = await adb("shell", "cat", "/proc/net/unix");
  const pids = [...unixList.matchAll(/@webview_devtools_remote_(\d+)/g)]
    .map((m) => Number(m[1]))
    .sort((a, b) => b - a);
  if (pids.length === 0) throw new Error("WebView devtools socket not found");

  for (const pid of pids) {
    const socketName = `webview_devtools_remote_${pid}`;
    const port = 9100 + Math.floor(Math.random() * 900);
    try {
      await adb("forward", `tcp:${port}`, `localabstract:${socketName}`);
      const r = await fetch(`http://localhost:${port}/json/list`, {
        signal: AbortSignal.timeout(2_000),
      });
      const list = (await r.json()) as CdpTarget[];
      if (Array.isArray(list) && list.some((t) => t.type === "page")) return port;
      await adb("forward", "--remove", `tcp:${port}`).catch(() => undefined);
    } catch {
      await adb("forward", "--remove", `tcp:${port}`).catch(() => undefined);
    }
  }
  throw new Error("No responding WebView CDP socket found");
}

async function cdpEval(
  cdpPort: number,
  expression: string,
  timeoutMs = 60_000,
): Promise<unknown> {
  const res = await fetch(`http://localhost:${cdpPort}/json/list`);
  const targets = (await res.json()) as CdpTarget[];
  const page = targets.find((t) => t.type === "page");
  if (!page) throw new Error("No page target in CDP");

  return new Promise((resolve, reject) => {
    const ws = new WebSocket(page.webSocketDebuggerUrl);
    const pending = new Map<number, { res: (v: unknown) => void; rej: (e: Error) => void }>();
    let nextId = 1;

    const timer = setTimeout(() => {
      ws.close();
      reject(new Error(`cdpEval timed out after ${timeoutMs}ms`));
    }, timeoutMs);

    const call = (method: string, params?: Record<string, unknown>): Promise<unknown> =>
      new Promise((res, rej) => {
        const id = nextId++;
        pending.set(id, { res, rej });
        ws.send(JSON.stringify({ id, method, params: params ?? {} }));
      });

    ws.on("message", (data) => {
      const msg = JSON.parse(data.toString()) as {
        id?: number;
        result?: unknown;
        error?: { message: string };
      };
      if (msg.id == null) return;
      const entry = pending.get(msg.id);
      if (!entry) return;
      pending.delete(msg.id);
      if (msg.error) entry.rej(new Error(msg.error.message));
      else entry.res(msg.result);
    });

    ws.on("open", async () => {
      try {
        await call("Runtime.enable");
        const r = (await call("Runtime.evaluate", {
          expression,
          returnByValue: true,
          awaitPromise: true,
        })) as {
          result: { type: string; value?: unknown; description?: string };
          exceptionDetails?: {
            text?: string;
            exception?: { description?: string; value?: unknown };
          };
        };
        clearTimeout(timer);
        ws.close();
        if (r.exceptionDetails) {
          const desc =
            r.exceptionDetails.exception?.description ??
            (r.exceptionDetails.exception?.value as string | undefined) ??
            r.exceptionDetails.text ??
            "unknown CDP exception";
          reject(new Error(`CDP eval exception: ${desc}`));
          return;
        }
        resolve(r.result.type === "undefined" ? undefined : (r.result.value ?? r.result.description));
      } catch (e) {
        clearTimeout(timer);
        ws.close();
        reject(e);
      }
    });

    ws.on("error", (e) => {
      clearTimeout(timer);
      reject(e);
    });
  });
}

// ---------------------------------------------------------------------------
// Polling helper
// ---------------------------------------------------------------------------

async function pollUntil<T>(
  fn: () => Promise<T | null | undefined>,
  options?: { timeoutMs?: number; pollMs?: number; label?: string },
): Promise<T> {
  const timeoutMs = options?.timeoutMs ?? 30_000;
  const pollMs = options?.pollMs ?? 300;
  const label = options?.label ?? "condition";
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const v = await fn().catch(() => null);
    if (v != null) return v;
    await new Promise((r) => setTimeout(r, pollMs));
  }
  throw new Error(`pollUntil(${label}) timed out after ${timeoutMs}ms`);
}

// ---------------------------------------------------------------------------
// Vite server management
// ---------------------------------------------------------------------------

let viteProc: ReturnType<typeof spawn> | undefined;

async function ensureViteRunning(): Promise<void> {
  // Check if already up (another process may have started it).
  try {
    const r = await fetch(`http://localhost:${VITE_PORT}/`, {
      signal: AbortSignal.timeout(1_000),
    });
    if (r.ok) {
      console.log("[perf] Vite dev server already running on port", VITE_PORT);
      return;
    }
  } catch {
    // not up yet
  }

  console.log("[perf] Starting Vite dev server...");
  viteProc = spawn("npx", ["vite", "--port", String(VITE_PORT), "--strictPort"], {
    cwd: resolve(import.meta.url.replace("file://", ""), "../../.."),
    env: { ...process.env, PIDROID_MOCK_LLM: "1", PIDROID_TEST_SEAM: "1" },
    stdio: "ignore",
    detached: false,
  });

  // Wait for it to come up.
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 300));
    try {
      const r = await fetch(`http://localhost:${VITE_PORT}/`, {
        signal: AbortSignal.timeout(1_000),
      });
      if (r.ok) {
        console.log("[perf] Vite dev server ready");
        return;
      }
    } catch {
      // keep polling
    }
  }
  throw new Error("Vite dev server did not start within 30s");
}

// ---------------------------------------------------------------------------
// Scroll benchmark helper
// ---------------------------------------------------------------------------

// Injects a chat population helper + longtask observer into the page, scrolls
// a message list, and returns the count of longtasks observed during scroll.
function makeScrollBenchScript(messageCount: number): string {
  return `
(async () => {
  // Wait for the worker to be fully booted (proxy for app being ready).
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    if (window.__pidroidTest?.isWorkerReady?.() === true) break;
    await new Promise(r => setTimeout(r, 200));
  }

  // Inject messages into DOM for scroll testing using a simple approach:
  // We'll look for a scrollable container and inject test messages.
  // This is approximate — the real message list is driven by agent output.
  // For the baseline, we measure longtask count during a synthetic scroll.

  // Find the chat message container or use document.body as fallback.
  const container = document.querySelector('.message-list, .chat-messages, [class*="message"], main')
    ?? document.body;

  // Create a temporary overflow container with many items to force scroll work.
  const bench = document.createElement('div');
  bench.id = '__perf_bench';
  bench.style.cssText = 'position:fixed;top:0;left:0;width:100%;height:100%;overflow-y:auto;background:white;z-index:9999;';

  for (let i = 0; i < ${messageCount}; i++) {
    const el = document.createElement('div');
    el.style.cssText = 'padding:8px 16px;border-bottom:1px solid #eee;';
    el.textContent = 'Message ' + i + ': Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam.';
    bench.appendChild(el);
  }
  document.body.appendChild(bench);

  // Observe long tasks during scroll.
  let longtaskCount = 0;
  const observer = new PerformanceObserver((list) => {
    longtaskCount += list.getEntries().length;
  });
  try {
    observer.observe({ type: 'longtask', buffered: false });
  } catch (_e) {
    // longtask not supported — return null
    bench.remove();
    return JSON.stringify({ longtasks: null, supported: false });
  }

  // Animate scroll from top to bottom in 30 rAF ticks.
  const totalHeight = bench.scrollHeight - bench.clientHeight;
  const steps = 30;
  for (let i = 0; i <= steps; i++) {
    bench.scrollTop = Math.round((i / steps) * totalHeight);
    await new Promise(r => requestAnimationFrame(r));
  }
  // A brief pause to let any trailing longtasks settle.
  await new Promise(r => setTimeout(r, 200));

  observer.disconnect();
  bench.remove();
  return JSON.stringify({ longtasks: longtaskCount, supported: true, messages: ${messageCount} });
})()
`.trim();
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

interface WorkerBootBreakdown {
  mountSnapshotMs: number;
  persistMs: number;
  opfsInitMs: number;
  approvalsMs: number;
  modelsJsonMs: number;
  authStorageMs: number;
  settingsMs: number;
  resourceLoaderMs: number;
  sessionManagerMs: number;
  runtimeMs: number;
  rpcServerMs: number;
  totalMs: number;
}

interface BenchmarkResult {
  device: string;
  androidVersion: string;
  sdk: string;
  date: string;
  reactRenderStartMs: number | null;
  firstPaintMs: number | null;
  workerReadyMs: number | null;
  workerBootBreakdown: WorkerBootBreakdown | null;
  jsToolMs: number | null;
  jsToolStatus: string | null;
  scroll100Longtasks: number | null;
  scroll1000Longtasks: number | null;
  longtaskSupported: boolean;
}

async function coldBootAndMeasure(): Promise<{
  reactRenderStartMs: number | null;
  firstPaintMs: number | null;
  workerReadyMs: number | null;
  workerBootBreakdown: WorkerBootBreakdown | null;
}> {
  console.log("[perf] Cold boot: force-stop + clear data...");
  await forceStopAndClear();

  console.log("[perf] Starting app...");
  const wallStart = Date.now();
  await startApp();

  // Wait for CDP socket.
  const cdpPort = await pollUntil(() => forwardCdp().catch(() => null), {
    timeoutMs: 45_000,
    pollMs: 500,
    label: "CDP socket",
  });
  console.log("[perf] CDP socket on port", cdpPort, `(${Date.now() - wallStart}ms wall)`);

  // Wait for workerReady to be populated (null until session_switched fires).
  const timings = await pollUntil(
    async () => {
      const raw = await cdpEval(
        cdpPort,
        "JSON.stringify(window.__pidroidPerfTimings ?? null)",
      ).catch(() => null);
      if (!raw || typeof raw !== "string") return null;
      const t = JSON.parse(raw) as {
        reactRenderStart: number | null;
        firstPaint: number | null;
        workerReady: number | null;
        workerBootBreakdown: WorkerBootBreakdown | null;
      } | null;
      if (!t || t.workerReady == null) return null;
      return t;
    },
    { timeoutMs: 120_000, pollMs: 1_000, label: "workerReady timing" },
  );

  console.log("[perf] Timings from device:", JSON.stringify(timings));
  if (timings.workerBootBreakdown) {
    const b = timings.workerBootBreakdown;
    console.log(
      `[perf] Worker boot breakdown: total=${b.totalMs.toFixed(0)}ms` +
      ` mountSnapshot=${b.mountSnapshotMs.toFixed(0)}` +
      ` persist=${b.persistMs.toFixed(0)} opfsInit=${b.opfsInitMs.toFixed(0)}` +
      ` approvals=${b.approvalsMs.toFixed(0)} modelsJson=${b.modelsJsonMs.toFixed(0)}` +
      ` authStorage=${b.authStorageMs.toFixed(0)} settings=${b.settingsMs.toFixed(0)}` +
      ` resourceLoader=${b.resourceLoaderMs.toFixed(0)} sessionManager=${b.sessionManagerMs.toFixed(0)}` +
      ` runtime=${b.runtimeMs.toFixed(0)} rpcServer=${b.rpcServerMs.toFixed(0)}`,
    );
  }
  return {
    reactRenderStartMs: timings.reactRenderStart,
    firstPaintMs: timings.firstPaint,
    workerReadyMs: timings.workerReady,
    workerBootBreakdown: timings.workerBootBreakdown ?? null,
  };
}

async function measureJsTool(cdpPort: number): Promise<{ ms: number | null; status: string | null }> {
  // The agent loop needs a provider credential to dispatch a prompt, even with
  // the mock LLM (it checks hasConfiguredAuth first). Mirror the Android
  // javascript spec: wait for the test seam to wire up, then seed a fake key.
  try {
    await cdpEval(
      cdpPort,
      `(async () => {
        const deadline = Date.now() + 30000;
        while (Date.now() < deadline) {
          if (typeof window.__pidroidTest?.serviceMode === 'boolean') break;
          await new Promise(r => setTimeout(r, 200));
        }
        if (typeof window.__pidroidTest?.setProviderApiKey !== 'function') {
          throw new Error('setProviderApiKey seam not available');
        }
        await window.__pidroidTest.setProviderApiKey('anthropic', 'sk-test-perf-' + Date.now());
        return 'seeded';
      })()`,
      35_000,
    );
  } catch (e) {
    console.error("[perf] js tool credential setup failed:", e);
    return { ms: null, status: "error" };
  }

  // Drive a javascript tool call end-to-end via the mock LLM's MOCK_TOOL_USE
  // sentinel: submit through the real editor, auto-approve the permission gate,
  // and time until the tool-call block leaves "pending". This first call also
  // pays the QuickJS WASM cold-start, which is the point of the measurement.
  const sentinel = `[MOCK_TOOL_USE:javascript:${JSON.stringify({ code: "return 'hello world';" })}]`;
  const script = `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const sentinel = ${JSON.stringify(sentinel)};

  const editor = await (async () => {
    const deadline = Date.now() + 15000;
    while (Date.now() < deadline) {
      const found = [...document.querySelectorAll('textarea')]
        .find(t => (t.placeholder || '').startsWith('Type a message'));
      if (found) return found;
      await sleep(200);
    }
    throw new Error('chat editor not found');
  })();

  const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value')?.set;
  if (!setter) throw new Error('HTMLTextAreaElement value setter unavailable');
  setter.call(editor, sentinel);
  editor.dispatchEvent(new Event('input', { bubbles: true }));
  await sleep(100);

  const t0 = performance.now();
  editor.dispatchEvent(new KeyboardEvent('keydown', {
    key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true,
  }));

  // Auto-approve the permission gate.
  {
    const deadline = Date.now() + 30000;
    let sheet;
    while (Date.now() < deadline) {
      sheet = document.querySelector('[role="dialog"].approval-sheet');
      if (sheet) break;
      await sleep(50);
    }
    if (!sheet) throw new Error('permission-gate ApprovalSheet did not appear');
    const button = [...sheet.querySelectorAll('button')]
      .find(b => b.textContent.trim() === 'Allow once');
    if (!button) throw new Error('"Allow once" button not found');
    button.click();
  }

  // Poll the javascript tool-call block until it leaves "pending".
  let status = null;
  const deadline = Date.now() + 60000;
  while (Date.now() < deadline) {
    const blocks = [...document.querySelectorAll('.msg-tool-call')]
      .filter(b => (b.querySelector('.tool-name')?.textContent || '').includes('javascript'));
    const block = blocks[blocks.length - 1];
    if (block) {
      status = block.querySelector('.tool-status')?.textContent || null;
      if (status && status !== 'pending') break;
    }
    await sleep(50);
  }
  const elapsed = performance.now() - t0;
  return JSON.stringify({ elapsed, status });
})()
`.trim();

  try {
    const raw = (await cdpEval(cdpPort, script, 90_000)) as string;
    const r = JSON.parse(raw) as { elapsed: number; status: string | null };
    console.log("[perf] js tool round-trip:", JSON.stringify(r));
    return { ms: Math.round(r.elapsed), status: r.status };
  } catch (e) {
    console.error("[perf] js tool round-trip failed:", e);
    return { ms: null, status: "error" };
  }
}

async function measureScroll(cdpPort: number, messageCount: number): Promise<{ longtasks: number | null; supported: boolean }> {
  try {
    const raw = (await cdpEval(cdpPort, makeScrollBenchScript(messageCount), 30_000)) as string;
    const r = JSON.parse(raw) as { longtasks: number | null; supported: boolean };
    console.log(`[perf] scroll ${messageCount} msgs:`, JSON.stringify(r));
    return r;
  } catch (e) {
    console.error(`[perf] scroll ${messageCount} failed:`, e);
    return { longtasks: null, supported: false };
  }
}

async function main(): Promise<void> {
  // Check emulator.
  const devices = (await adb("devices"))
    .split("\n")
    .slice(1)
    .map((l) => l.split("\t")[0]?.trim())
    .filter((s): s is string => !!s);
  if (devices.length === 0) {
    throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
  }
  console.log("[perf] Devices:", devices.join(", "));

  const deviceInfo = await getDeviceInfo();
  console.log("[perf] Device:", JSON.stringify(deviceInfo));

  // Ensure adb reverse is set up so the emulator can reach Vite.
  await ensureViteRunning();
  await adb("reverse", "tcp:1420", "tcp:1420");

  // Run 2 cold boots and take the second (first warms the JIT / OS cache).
  console.log("\n[perf] === Run 1 (warm-up) ===");
  await coldBootAndMeasure();

  console.log("\n[perf] === Run 2 (measured) ===");
  const boot = await coldBootAndMeasure();

  // Get CDP port for the already-running app.
  const cdpPort = await pollUntil(() => forwardCdp().catch(() => null), {
    timeoutMs: 10_000,
    pollMs: 500,
    label: "CDP port (post-boot)",
  });

  const jsTool = await measureJsTool(cdpPort);
  const scroll100 = await measureScroll(cdpPort, 100);
  const scroll1000 = await measureScroll(cdpPort, 1000);

  await adb("forward", "--remove-all").catch(() => undefined);

  const result: BenchmarkResult = {
    device: `${deviceInfo.model} (emulator-5554)`,
    androidVersion: deviceInfo.version,
    sdk: deviceInfo.sdk,
    date: new Date().toISOString().slice(0, 10),
    reactRenderStartMs: boot.reactRenderStartMs != null ? Math.round(boot.reactRenderStartMs) : null,
    firstPaintMs: boot.firstPaintMs != null ? Math.round(boot.firstPaintMs) : null,
    workerReadyMs: boot.workerReadyMs != null ? Math.round(boot.workerReadyMs) : null,
    workerBootBreakdown: boot.workerBootBreakdown,
    jsToolMs: jsTool.ms,
    jsToolStatus: jsTool.status,
    scroll100Longtasks: scroll100.longtasks,
    scroll1000Longtasks: scroll1000.longtasks,
    longtaskSupported: scroll100.supported,
  };

  // Print results.
  printMarkdownTable(result);
  writeResultsToFile(result);
}

function na(v: number | null | string): string {
  if (v == null) return "N/A";
  if (typeof v === "string") return v;
  return String(v);
}

function printMarkdownTable(r: BenchmarkResult): void {
  console.log("\n\n=== PERFORMANCE BASELINE RESULTS ===\n");
  console.log(`Device: ${r.device}`);
  console.log(`Android: ${r.androidVersion} (API ${r.sdk})`);
  console.log(`Date: ${r.date}`);
  console.log();
  console.log("| Metric | Value | Target |");
  console.log("|---|---|---|");
  console.log(`| Cold launch → reactRenderStart | ${r.reactRenderStartMs != null ? r.reactRenderStartMs + " ms" : "N/A"} | — |`);
  console.log(`| Cold launch → firstPaint | ${r.firstPaintMs != null ? r.firstPaintMs + " ms" : "N/A"} | < 1500 ms |`);
  console.log(`| Cold launch → workerReady | ${r.workerReadyMs != null ? r.workerReadyMs + " ms" : "N/A"} | < 3000 ms |`);
  console.log(`| javascript tool round-trip (mock LLM, first call) | ${r.jsToolMs != null ? r.jsToolMs + " ms" : "N/A"} | — |`);
  console.log(`| javascript tool status | ${na(r.jsToolStatus)} | ok |`);
  console.log(`| 100-msg scroll longtasks | ${r.longtaskSupported ? na(r.scroll100Longtasks) : "N/A — no longtask API"} | 0 |`);
  console.log(`| 1000-msg scroll longtasks | ${r.longtaskSupported ? na(r.scroll1000Longtasks) : "N/A — no longtask API"} | 0 |`);

  if (r.workerBootBreakdown) {
    const b = r.workerBootBreakdown;
    console.log();
    console.log("### Worker boot breakdown\n");
    console.log("| Phase | Duration |");
    console.log("|---|---|");
    console.log(`| Mount snapshot + driver setup | ${b.mountSnapshotMs.toFixed(0)} ms |`);
    console.log(`| navigator.storage.persist() | ${b.persistMs.toFixed(0)} ms |`);
    console.log(`| OPFS init (initOPFSStub) | ${b.opfsInitMs.toFixed(0)} ms |`);
    console.log(`| Approvals prime + write | ${b.approvalsMs.toFixed(0)} ms |`);
    console.log(`| models.json prime + write | ${b.modelsJsonMs.toFixed(0)} ms |`);
    console.log(`| StrongholdAuthStorage.create | ${b.authStorageMs.toFixed(0)} ms |`);
    console.log(`| Settings handles prime | ${b.settingsMs.toFixed(0)} ms |`);
    console.log(`| OPFSResourceLoader.loadExtensionsAsync | ${b.resourceLoaderMs.toFixed(0)} ms |`);
    console.log(`| SessionManager.create + prime | ${b.sessionManagerMs.toFixed(0)} ms |`);
    console.log(`| createAgentSessionRuntime | ${b.runtimeMs.toFixed(0)} ms |`);
    console.log(`| createPiRpcServer (final wiring) | ${b.rpcServerMs.toFixed(0)} ms |`);
    console.log(`| **Total (worker init)** | **${b.totalMs.toFixed(0)} ms** |`);
  }
}

function writeResultsToFile(r: BenchmarkResult): void {
  // Write to a temporary JSON file so the baseline doc can be authored from it.
  const outPath = resolve(
    import.meta.url.replace("file://", ""),
    "../../../docs/performance/baseline-2026-05.raw.json",
  );
  writeFileSync(outPath, JSON.stringify(r, null, 2));
  console.log(`\n[perf] Raw results written to ${outPath}`);
}

// Cleanup on exit.
process.on("exit", () => {
  if (viteProc) viteProc.kill("SIGKILL");
});
process.on("SIGINT", () => {
  if (viteProc) viteProc.kill("SIGKILL");
  process.exit(1);
});
process.on("SIGTERM", () => {
  if (viteProc) viteProc.kill("SIGKILL");
  process.exit(1);
});

main().catch((e) => {
  console.error("[perf] FATAL:", e);
  if (viteProc) viteProc.kill("SIGKILL");
  process.exit(1);
});
