// WASM persistent code-cache heuristic — measures whether V8's persistent WASM
// code cache survives an Android process restart.
//
// BACKGROUND
// ----------
// BashToolEnv compiles each bundled tool module via
// `WebAssembly.compileStreaming(fetch("/wasm/<name>"))`. V8 keeps a persistent
// on-disk code cache keyed by the response, so a warm boot *should* skip the
// expensive recompilation of large modules (coreutils.wasm is ~9.5 MB). But the
// code cache has NO observable JS API — the only signal is the wall-clock delta
// of compileStreaming between a cold start (cache wiped) and a warm start (cache
// preserved). `src/agent/bash-tool-env.ts` emits a `[wasm-timing] <name>
// compiled in <ms>ms` line per module; this spec scrapes those from logcat.
//
// METHOD
// ------
//   1. COLD boot: force-stop + `pm clear` (wipes the app data dir, including the
//      WebView/V8 code cache) → boot → run one bash command to trigger lazy WASM
//      init → scrape cold compile times.
//   2. WARM boot: force-stop WITHOUT `pm clear` (preserves the on-disk code
//      cache) → boot → run bash → scrape warm compile times.
//   3. Compare. If warm << cold for the large modules, the cache survived.
//
// This is an OPT-IN diagnostic (mirrors bash.spec Test 12): it does two full
// boots (~slow) and its core question — did the cache survive — is exactly the
// thing under investigation, so a hard pass/fail would be flaky in CI. Enable
// with PIDROID_WASM_CACHE_TEST=1. With PIDROID_WASM_CACHE_STRICT=1 it also
// asserts warm total < cold total (use only when you expect caching to work).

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
import { makeSendBashScript, makeWasmRecompileProbe } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Boot helper (parameterized: cold wipes app data, warm preserves it)
// ---------------------------------------------------------------------------

/**
 * Boots the app and returns a live CDP port. When `clearData` is true the app
 * data dir is wiped first (cold start, no code cache). When false the data dir
 * — and therefore the V8 persistent code cache — is preserved across the
 * force-stop (warm start). logcat is always cleared so timing lines scraped
 * after boot belong to this run only.
 */
async function bootApp(clearData: boolean): Promise<number> {
  await forceStopApp();
  if (clearData) {
    await clearAppData();
  }
  await clearLogcat();
  // Force the in-process worker path (see bash.spec for the full rationale):
  // deny SYSTEM_ALERT_WINDOW so AgentService cannot host the worker in a hidden
  // WebView. The in-process worker is what compiles WASM via compileStreaming.
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  await waitFor(
    0,
    async () => {
      try {
        await forwardWebViewCdp();
        return true;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket (initial)" },
  );
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );
  return waitFor(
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
}

/**
 * Triggers lazy WASM compilation by running one bash command, then scrapes the
 * `[wasm-timing]` instrumentation lines from logcat. Returns module name → ms.
 */
async function measureCompile(cdpPort: number): Promise<Map<string, number>> {
  // Any bash command triggers BashToolEnv.ensureInitialized() → compileStreaming.
  await evaluateInTarget(cdpPort, "page", makeSendBashScript("echo warmup"));
  const log = await dumpLogcat();
  return parseTimings(log);
}

function parseTimings(log: string): Map<string, number> {
  const pattern = /\[wasm-timing\] (\S+) compiled in ([\d.]+)ms/g;
  const out = new Map<string, number>();
  for (const m of log.matchAll(pattern)) {
    // If a module somehow logs twice, keep the first (the init compile).
    if (!out.has(m[1]!)) out.set(m[1]!, Number(m[2]!));
  }
  return out;
}

function total(timings: Map<string, number>): number {
  let sum = 0;
  for (const ms of timings.values()) sum += ms;
  return sum;
}

// ---------------------------------------------------------------------------
// Suite (opt-in)
// ---------------------------------------------------------------------------

const enabled = process.env["PIDROID_WASM_CACHE_TEST"] === "1";
const strict = process.env["PIDROID_WASM_CACHE_STRICT"] === "1";

describe.skipIf(!enabled)("wasm persistent code-cache heuristic", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error(
        "No emulator/device attached. Run `emulator -avd <name>` first.",
      );
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "compares cold vs warm WASM compile times across a process restart",
    async () => {
      // ── Cold boot: app data wiped, no code cache ──
      const coldPort = await bootApp(true);
      const cold = await measureCompile(coldPort);
      console.log(
        "[wasm-cache] COLD compile times:",
        JSON.stringify(Object.fromEntries(cold)),
      );

      // ── Warm boot: force-stop WITHOUT clearing data → code cache preserved ──
      const warmPort = await bootApp(false);
      const warm = await measureCompile(warmPort);
      console.log(
        "[wasm-cache] WARM compile times:",
        JSON.stringify(Object.fromEntries(warm)),
      );

      // Instrumentation must produce parseable numbers on both boots — this is
      // the deterministic, CI-safe part of the test.
      expect(cold.size, "no [wasm-timing] lines on cold boot").toBeGreaterThan(0);
      expect(warm.size, "no [wasm-timing] lines on warm boot").toBeGreaterThan(0);

      // ── Heuristic verdict (logged, not asserted unless STRICT) ──
      const coldTotal = total(cold);
      const warmTotal = total(warm);
      const speedup = coldTotal > 0 ? coldTotal / warmTotal : 0;
      const perModule: string[] = [];
      for (const name of cold.keys()) {
        const c = cold.get(name)!;
        const w = warm.get(name);
        perModule.push(
          w === undefined
            ? `  ${name}: cold ${c.toFixed(1)}ms / warm (missing)`
            : `  ${name}: cold ${c.toFixed(1)}ms → warm ${w.toFixed(1)}ms (${(c / w).toFixed(2)}×)`,
        );
      }
      const verdict =
        warmTotal < coldTotal * 0.7
          ? "LIKELY WARM — code cache appears to survive restart"
          : "LIKELY COLD — no meaningful speedup; cache probably not persisted";
      console.log(
        `[wasm-cache] verdict: ${verdict}\n` +
          `  cold total: ${coldTotal.toFixed(1)}ms\n` +
          `  warm total: ${warmTotal.toFixed(1)}ms\n` +
          `  overall speedup: ${speedup.toFixed(2)}×\n` +
          perModule.join("\n"),
      );

      if (strict) {
        expect(
          warmTotal,
          `STRICT: warm total (${warmTotal.toFixed(1)}ms) not faster than cold (${coldTotal.toFixed(1)}ms)`,
        ).toBeLessThan(coldTotal);
      }
    },
    300_000,
  );

  it(
    "re-uses the cache when re-compiling in the same process (no restart)",
    async () => {
      // One boot, no restart. Compile the largest module three times in a row
      // in the same WebView process and compare. This isolates the IN-PROCESS
      // cache (V8 in-memory code cache + the process HTTP cache) from the
      // cross-restart persistence question above. If even this shows no speedup,
      // the serving path is fundamentally not cacheable on this WebView and no
      // header change could enable persistent caching.
      const port = await bootApp(true);
      const raw = (await evaluateInTarget(
        port,
        "page",
        makeWasmRecompileProbe("coreutils.wasm", 3),
      )) as string;
      const { url, times } = JSON.parse(raw) as { url: string; times: number[] };

      console.log(
        `[wasm-cache] in-process re-compile of ${url}: ${times.map((t) => `${t}ms`).join(" → ")}`,
      );

      expect(times.length, "probe returned no timings").toBeGreaterThanOrEqual(2);
      const first = times[0]!;
      const best = Math.min(...times.slice(1));
      const verdict =
        best < first * 0.7
          ? "CACHE USED in-process — re-compile is faster"
          : "NO in-process speedup — response appears non-cacheable on this WebView";
      console.log(
        `[wasm-cache] in-process verdict: ${verdict} (first ${first}ms, best-subsequent ${best}ms, ${(first / best).toFixed(2)}×)`,
      );

      if (strict) {
        expect(
          best,
          `STRICT: in-process re-compile (${best}ms) not faster than first (${first}ms)`,
        ).toBeLessThan(first);
      }
    },
    180_000,
  );
});
