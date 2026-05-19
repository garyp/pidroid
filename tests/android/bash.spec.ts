// Phase 3b smoke test — wash.wasm boot + basic command execution on a real
// Android emulator. Proves the JSPI capability probe, WASM module loading via
// Tauri asset_serving, and the Pi RPC `bash` command end-to-end.
//
// Four goals:
//   1. wash.wasm loads at worker boot (BashToolEnv.degraded === false).
//   2. `wash -c "echo hello"` exits 0 and stdout contains "hello".
//   3. `wash -c "exit 7"` propagates exit code 7 correctly.
//   4. (diagnostic) Collect which WASI syscalls wash invokes that return
//      NOTSUP — these become the punch list for the next task.
//
// Each test clears app data so OPFS state doesn't bleed across runs.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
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
import { makeSendBashScript } from "./fixtures/page-scripts";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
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
  // Wait for the agent worker boot marker so we know BashToolEnv.initialize()
  // has completed before we inspect logcat or send bash commands.
  await waitFor(
    cdpPort,
    async () => {
      const log = await dumpLogcat();
      return log.includes("[pidroid] agent worker started") ? true : undefined;
    },
    { timeoutMs: 60_000, pollMs: 500, label: "agent worker boot marker" },
  );
  return cdpPort;
}

function extractWasiNotsupSyscalls(log: string): string[] {
  const pattern = /\[wasi-fs-tauri\] (\w+): not implemented/g;
  const seen = new Set<string>();
  for (const m of log.matchAll(pattern)) {
    seen.add(m[1]!);
  }
  return [...seen].sort();
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("phase-3b bash smoke", () => {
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

  // ── Test 1 ──────────────────────────────────────────────────────────────
  // wash.wasm loads at boot: logcat must NOT contain "BashToolEnv degraded"
  // (JSPI missing) or "failed to load wash.wasm" (asset fetch failed), AND
  // the worker boot marker must appear (worker.ts line 292).
  //
  // KNOWN ISSUE (as of 2026-05-19): asset_serving.rs uses std::fs::read with
  // BaseDirectory::Resource, which on Android resolves to an
  // "asset://localhost/..." URL that the OS cannot open as a file path.
  // Fix: use app.path().resolve() with an APK-aware read strategy (e.g.
  // reqwest or tauri's asset protocol reader) instead of std::fs::read.
  // See: bash.spec.ts Test 1 failure + logcat "[BashToolEnv] failed to load".
  it(
    "wash.wasm loads at boot (BashToolEnv not degraded)",
    async () => {
      await bootApp();
      const log = await dumpLogcat();

      const jspiMissing = log.includes("BashToolEnv degraded") ||
        log.includes("WebAssembly.promising");
      const loadFailed = log.includes("failed to load wash.wasm");
      const workerBooted = log.includes("[pidroid] agent worker started");

      // Surface the logcat slice around BashToolEnv for diagnostics.
      const bashLines = log
        .split("\n")
        .filter((l) => l.includes("[BashToolEnv]") || l.includes("wash.wasm") || l.includes("BashToolEnv"))
        .join("\n");
      if (bashLines) {
        console.log("[bash.spec] BashToolEnv-related logcat:\n", bashLines);
      }

      expect(workerBooted, "worker boot marker missing from logcat").toBe(true);
      expect(jspiMissing, "JSPI is not available — BashToolEnv is degraded").toBe(false);
      expect(loadFailed, "wash.wasm failed to load — see KNOWN ISSUE comment above").toBe(false);
    },
    120_000,
  );

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // `wash -c "echo hello"` — Phase 3c/T5 target: subprocess spawn via
  // wasi_ext_spawn → coreutils.wasm dispatch → stdout "hello\n", exitCode 0.
  //
  // Phase 3c/T5 registers the spawn handler: when wash calls wasi_ext_spawn
  // with path="/usr/bin/echo", our handler resolves to coreutils.wasm,
  // spawns a child tool worker, JSPI-suspends until the child exits, then
  // writes [exitCode=0, childPid=0] to the output buffer.
  //
  // If echo STILL FAILS after T5 ships, the test keeps a "limitation" variant
  // and the task reports DONE_WITH_CONCERNS instead of DONE.
  it(
    'wash -c "echo hello" exits 0 and produces stdout "hello"',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('echo hello'),
      )) as string;

      const log = await dumpLogcat();
      const notsupSyscalls = extractWasiNotsupSyscalls(log);
      if (notsupSyscalls.length > 0) {
        console.log(
          "[bash.spec] WASI NOTSUP syscalls invoked by wash:\n  - " +
            notsupSyscalls.join("\n  - "),
        );
      }

      // Diagnostic: dump wasi-fs-tauri, tool-worker, and shim lines to understand execution flow.
      const diagLines = log
        .split("\n")
        .filter((l) =>
          l.includes("[wasi-fs-tauri]") ||
          l.includes("[tool-worker]") ||
          l.includes("[wasi-ext]") ||
          l.includes("[BashToolEnv]") ||
          l.includes("[shim]")
        )
        .join("\n");
      if (diagLines) {
        console.log("[bash.spec] diagnostic lines from logcat:\n", diagLines);
      } else {
        console.log("[bash.spec] NO diagnostic lines found in logcat — worker logging may be missing");
      }

      // No uncaught worker errors — wash + coreutils should run cleanly.
      const uncaught = log
        .split("\n")
        .filter((l) => /E Tauri\/Console.*Uncaught/.test(l))
        .filter((l) => !l.includes("WebSocket connection"))
        .join("\n");
      expect(uncaught, `Worker uncaught errors:\n${uncaught}`).toBe("");

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] echo hello result:", JSON.stringify(result));

      expect(result.stdout, "stdout should contain 'hello'").toContain("hello");
      expect(result.exitCode, "exit code should be 0").toBe(0);
    },
    120_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // `wash -c "exit 7"` returns exit code 7.
  it(
    'wash -c "exit 7" propagates exit code 7',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('exit 7'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] exit 7 result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 7").toBe(7);
    },
    120_000,
  );

  // ── Test 4 ──────────────────────────────────────────────────────────────
  // T7+T8 end-to-end smoke: write a file to /work then read it back.
  //
  // Exercises the full Tauri fs_bridge path for a non-dangerous path (no
  // approval enforcement fires). Confirms T7 /work writes work on-device
  // and that T8's ERRNO_PERM mapping doesn't break normal I/O.
  it(
    'wash -c "echo hi > /work/test.txt && cat /work/test.txt" writes and reads /work',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('echo hi > /work/test.txt && cat /work/test.txt'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] /work write+read result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'hi'").toContain("hi");
    },
    120_000,
  );

  // ── Test 5 ──────────────────────────────────────────────────────────────
  // Diagnostic: collect ALL WASI NOTSUP syscalls wash invoked across the
  // suite run so far. Skipped by default (always passes, burns ~120s for zero
  // CI signal). Enable by setting PIDROID_BASH_DIAGNOSTIC=1 when running the
  // Android test suite manually.
  const runDiagnostic = process.env["PIDROID_BASH_DIAGNOSTIC"] === "1";
  it.skipIf(!runDiagnostic)("(diagnostic) collect WASI NOTSUP syscalls from logcat", async () => {
    await bootApp();
    // Run both echo hello and exit 7 again so we get syscall data even if
    // the earlier tests were skipped or aborted.
    const cdpPort = await (async () => {
      const p = await forwardWebViewCdp().catch(async () => {
        await bootApp();
        return forwardWebViewCdp();
      });
      return p;
    })();

    try {
      await evaluateInTarget(cdpPort, "page", makeSendBashScript('echo hello'));
    } catch {
      // best-effort
    }
    try {
      await evaluateInTarget(cdpPort, "page", makeSendBashScript('exit 7'));
    } catch {
      // best-effort
    }

    const log = await dumpLogcat();
    const notsupSyscalls = extractWasiNotsupSyscalls(log);

    console.log(
      "[bash.spec][diagnostic] WASI syscalls returned NOTSUP (punch list for Phase 3b T5+):",
      notsupSyscalls.length === 0
        ? "none — all syscalls wash needed are implemented!"
        : "\n  - " + notsupSyscalls.join("\n  - "),
    );

    // Collect BashToolEnv load warnings for the report.
    const loadWarnings = log
      .split("\n")
      .filter((l) => l.includes("[BashToolEnv]"))
      .join("\n");
    if (loadWarnings) {
      console.log("[bash.spec][diagnostic] BashToolEnv warnings:\n", loadWarnings);
    }

    // This test always passes — it's a diagnostic data collector.
    expect(Array.isArray(notsupSyscalls)).toBe(true);
  }, 120_000);
});
