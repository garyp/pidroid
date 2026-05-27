// Phase 3c smoke test — wash.wasm boot + comprehensive command execution on a
// real Android emulator. Covers:
//   1. wash.wasm loads at boot (BashToolEnv.degraded === false).
//   2. `echo hello` (subprocess dispatch via coreutils).
//   3. `exit 7` (wash builtin — exit code propagation).
//   4. `echo hi > /test.txt && cat /test.txt` (redirect + Tauri sandbox root I/O).
//   5. `cd /tmp && pwd` (wash builtin: cd + pwd).
//   6. `export FOO=bar && env | grep FOO` (wash builtin: export; env via coreutils).
//   7. `echo first; echo second` (sequential commands — semicolon separation).
//   8. `echo hello | cat` (pipe via wash's file-based simulation).
//   9. `mkdir /mktest && echo marker > /mktest/f.txt && cat /mktest/f.txt` (mkdir + write + cat).
//  10. `echo line1 > /a.txt && echo line2 >> /a.txt && cat /a.txt`
//      (append redirect + multi-line file read).
//  11. (diagnostic, opt-in) Collect all WASI NOTSUP syscalls from logcat.
//
// Each test clears app data so OPFS state doesn't bleed across runs.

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
import { makeSendBashScript } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView
  // overlay. This forces App.tsx to fall back to the in-process worker path,
  // which is required for bash command execution (the service-transport path
  // does not yet support bash execution end-to-end and hangs indefinitely).
  //
  // Without this denial, SYSTEM_ALERT_WINDOW may still be granted from a
  // previous foreground-service spec run (pm clear does not revoke appops
  // overrides on Android). The denial is re-applied on every bootApp() so
  // each test starts with the same in-process-worker path.
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  // Wait until the WebView CDP socket appears at least once. We don't keep
  // this port — the WebView process can restart during the boot sequence
  // (new PID → new abstract socket name) so the forward set up here would be
  // stale by the time we return. We re-acquire below after the full boot.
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
  // Wait for the agent worker boot marker so we know BashToolEnv.initialize()
  // has completed before we inspect logcat or send bash commands.
  //
  // Timeout is 90s to accommodate the T5d service-mode boot path.
  // On Android, App.tsx first tries to start AgentService and waits up to 15s
  // for the service WebView worker to boot (waitForAgentReady). Since we deny
  // SYSTEM_ALERT_WINDOW above, the service cannot create the hidden WebView and
  // AGENT_WORKER_READY is never set. App.tsx times out at 15s and falls back to
  // the in-process worker, which boots in ~3-5s. Worst case: 15s service timeout
  // + 5s in-process boot = ~20s. 90s gives 4x headroom.
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      // Use long-form marker to avoid the race fixed in commit 15ce873: the
      // short form "[pidroid] agent worker started" appears in App.tsx's error
      // message too, which could cause a false-positive match.
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );
  // Re-acquire a fresh CDP port now that the full worker boot is confirmed.
  // The port from the initial forwardWebViewCdp() call is stale: the 90-s boot
  // wait spans the AgentService 15-s timeout + in-process worker init, during
  // which the WebView process restarts (new PID → new abstract socket name).
  // Using the old forward causes ECONNREFUSED in evaluateInTarget (observed as
  // Test 2 failing while Tests 3–10 pass, since those each call bootApp() fresh).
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

describe("phase-3c bash smoke", () => {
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
  // T7+T8 end-to-end smoke: write a file to the Tauri sandbox root then read it back.
  //
  // Exercises the full Tauri fs_bridge path for a non-dangerous path (no
  // approval enforcement fires). Confirms T7 writes to the sandbox root work
  // on-device and that T8's ERRNO_PERM mapping doesn't break normal I/O.
  it(
    'wash -c "echo hi > /test.txt && cat /test.txt" writes and reads Tauri sandbox root',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('echo hi > /test.txt && cat /test.txt'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] sandbox root write+read result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'hi'").toContain("hi");
    },
    120_000,
  );

  // ── Test 5 ──────────────────────────────────────────────────────────────
  // Wash builtin: `cd` changes the working directory; `pwd` prints it.
  // Both are wash builtins — no subprocess dispatch needed.
  it(
    'wash -c "cd /tmp && pwd" changes directory to /tmp',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('cd /tmp && pwd'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] cd+pwd result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain '/tmp'").toContain("/tmp");
    },
    120_000,
  );

  // ── Test 6 ──────────────────────────────────────────────────────────────
  // Wash builtins: `export` sets an env var; `env` lists env vars.
  //
  // `env` is implemented as a spawn pseudo-builtin in wasi-ext-syscalls-impl.ts
  // (Phase 3c deferred item 1). When wash calls wasi_ext_spawn with
  // path=/usr/bin/env the handler reads the current process env and writes
  // KEY=VALUE lines to stdout, then exits 0 — no coreutils.wasm needed.
  //
  // Asserts directly on env's stdout rather than piping through `grep` —
  // grep is not in our bundled coreutils.wasm (uutils ships coreutils;
  // grep/sed/awk are separate utilities). Sticking to `env` keeps this
  // test focused on the env-builtin behavior without coupling to a
  // utility we haven't yet bundled.
  it(
    'wash -c "export FOO=bar && env" includes the exported variable',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('export FOO=bar && env'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] export+env result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'FOO=bar'").toContain("FOO=bar");
    },
    120_000,
  );

  // ── Test 7 ──────────────────────────────────────────────────────────────
  // Sequential commands separated by `;`. Wash must execute both and
  // collect stdout from each in order.
  it(
    'wash -c "echo first; echo second" produces both lines in order',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('echo first; echo second'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] sequential commands result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'first'").toContain("first");
      expect(result.stdout, "stdout should contain 'second'").toContain("second");
    },
    120_000,
  );

  // ── Test 8 ──────────────────────────────────────────────────────────────
  // Pipe: `echo hello | cat`. Wash simulates pipes via a temp file: echo's
  // stdout is written to a /tmp pipe file, which cat reads as stdin.
  //
  // Fixed (phase-3c-follow-up): spawnViaPort now serializes the parent's MemFS
  // root and includes it as memfsSnapshot in the ToolRunRequest. entry.ts
  // rehydrates it before running the child, so cat can read the pipe file that
  // echo wrote. After cat exits, entry.ts sends the child's MemFS diff back in
  // the "done" message and spawnViaPort merges it into the parent's MemFS.
  it(
    'wash -c "echo hello | cat" pipes echo output through cat',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('echo hello | cat'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] pipe result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'hello'").toContain("hello");
    },
    120_000,
  );

  // ── Test 9 ──────────────────────────────────────────────────────────────
  // Tauri sandbox root mkdir: `mkdir /subdir` should create an entry in the
  // real app_data_dir and `ls /` should then list it alongside the system
  // dirs (cache, files, shared_prefs).
  //
  // Diagnostic logging in wasi-fs-tauri.ts path_create_directory and
  // fd_readdir will appear in logcat when this runs, so any failure can be
  // traced from the logs.
  it(
    'wash -c "mkdir /subdir && ls /" creates directory and lists it',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('mkdir /subdir && ls /'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] mkdir+ls result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'subdir'").toContain("subdir");
    },
    120_000,
  );

  // ── Test 10 ──────────────────────────────────────────────────────────────
  // Tauri sandbox mkdir + file write + read: exercises mkdir, redirect, and
  // cat as a complete round-trip. Even if ls / ordering is non-deterministic,
  // reading back the written file confirms mkdir + write both landed in the
  // same Tauri-backed directory.
  it(
    'wash -c "mkdir /mktest && echo marker > /mktest/f.txt && cat /mktest/f.txt" exercises mkdir in sandbox',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('mkdir /mktest && echo marker > /mktest/f.txt && cat /mktest/f.txt'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] mkdir+write+cat result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'marker'").toContain("marker");
    },
    120_000,
  );

  // ── Test 11 ──────────────────────────────────────────────────────────────
  // Append redirect: write line1 with `>`, then append line2 with `>>`,
  // then cat the file.
  //
  // (was Test 10 before mkdir+ls and mkdir+write+cat tests were added)
  //
  // Fixed (phase-3c-follow-up): spawnViaPort now pre-loads existing file
  // content from Tauri via invokeFn for any work-file fd opened with
  // REDIRECT_APPEND (appendMode=true). cachedContents is initialized to the
  // existing bytes and offset is set to cachedContents.length, so the child's
  // stdout chunk is appended after the pre-loaded content on flush.
  it(
    'wash -c "echo line1 > /a.txt && echo line2 >> /a.txt && cat /a.txt" appends and reads',
    async () => {
      const cdpPort = await bootApp();

      const rawResult = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSendBashScript('echo line1 > /a.txt && echo line2 >> /a.txt && cat /a.txt'),
      )) as string;

      const result = JSON.parse(rawResult) as {
        stdout: string;
        stderr: string;
        exitCode: number | null;
        runId: string;
      };

      console.log("[bash.spec] append redirect result:", JSON.stringify(result));

      expect(result.exitCode, "exit code should be 0").toBe(0);
      expect(result.stdout, "stdout should contain 'line1'").toContain("line1");
      expect(result.stdout, "stdout should contain 'line2'").toContain("line2");
    },
    120_000,
  );

  // ── Test 12 ──────────────────────────────────────────────────────────────
  // Diagnostic: collect ALL WASI NOTSUP syscalls wash invoked across the
  // suite run so far. Skipped by default (always passes, burns ~120s for zero
  // CI signal). Enable by setting PIDROID_BASH_DIAGNOSTIC=1 when running the
  // Android test suite manually.
  const runDiagnostic = process.env["PIDROID_BASH_DIAGNOSTIC"] === "1";
  it.skipIf(!runDiagnostic)("(diagnostic) collect WASI NOTSUP syscalls from logcat", async () => {
    await bootApp();
    // Run echo hello and exit 7 again so we get syscall data even if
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
      "[bash.spec][diagnostic] WASI syscalls returned NOTSUP (remaining punch list):",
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
