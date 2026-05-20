// Vitest globalSetup for the Android emulator suite.
//
// Responsibilities:
//   - Spawn a Vite dev server with PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1
//     so the LLM mock alias and the window.__pidroidTest seam are baked into
//     the served bundle.
//   - adb reverse tcp:1420 → 1420 so the emulator's WebView can reach
//     the host's Vite server at http://localhost:1420.
//   - Tear it all down at the end of the suite.
//
// The debug-mode APK (built with `tauri android build --debug`) expects a
// live dev server. We can't use a release APK because Wry only exposes
// WebView CDP (`setWebContentsDebuggingEnabled(true)`) in debug builds —
// without CDP the test harness has no way to introspect the page.

import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { existsSync } from "node:fs";
import { resolve } from "node:path";

const exec = promisify(execFile);

const PORT = 1420;

function adbBin(): string {
  const fromEnv = process.env.ADB;
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  const fromSdk = resolve(
    process.env.ANDROID_HOME ?? `${process.env.HOME}/Android/Sdk`,
    "platform-tools/adb",
  );
  return existsSync(fromSdk) ? fromSdk : "adb";
}

let viteProc: ReturnType<typeof spawn> | undefined;

async function waitForServer(url: string, timeoutMs = 30_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(1_000) });
      if (r.ok) return;
    } catch {
      // not up yet
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Vite dev server did not respond at ${url} within ${timeoutMs}ms`);
}

export async function setup(): Promise<void> {
  const adb = adbBin();

  // 1. Spawn `vite` directly (not via `npm run dev` which spawns under bash;
  //    we want fine-grained control over the lifetime). PIDROID_MOCK_LLM=1
  //    activates the llm-fetch swap; PIDROID_TEST_SEAM=1 exposes
  //    window.__pidroidTest for credential helpers.
  viteProc = spawn("npx", ["vite", "--port", String(PORT), "--strictPort"], {
    cwd: process.cwd(),
    env: { ...process.env, PIDROID_MOCK_LLM: "1", PIDROID_TEST_SEAM: "1" },
    stdio: "ignore",
    detached: false,
  });

  // Register signal handlers so Vite is killed even on Ctrl-C or crash —
  // without this the process holds port 1420 and the next run dies with
  // --strictPort. Also remove the adb reverse mapping.
  const cleanup = () => {
    viteProc?.kill("SIGKILL");
    viteProc = undefined;
    void exec(adbBin(), ["reverse", "--remove", "tcp:1420"]).catch(() => {});
  };
  process.once("SIGINT", cleanup);
  process.once("SIGTERM", cleanup);
  process.once("exit", cleanup);

  await waitForServer(`http://localhost:${PORT}/`, 30_000);

  // 2. Make the host's Vite server reachable inside the emulator. `adb
  //    reverse` routes the emulator's outgoing connections to localhost:N
  //    back to the host's localhost:N.
  await exec(adb, ["reverse", "tcp:1420", "tcp:1420"]);

  // 3. Start with SYSTEM_ALERT_WINDOW denied so the first spec that runs
  //    (regardless of order) boots in in-process-worker mode. The
  //    foreground-service spec explicitly grants and revokes it for its own
  //    tests; all other specs need in-process mode for correct Pi RPC
  //    behaviour (the service relay does not yet support all Pi RPC
  //    commands end-to-end).
  await exec(adb, ["shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny"]).catch(
    () => undefined,
  );
}

export async function teardown(): Promise<void> {
  if (viteProc) {
    viteProc.kill("SIGKILL");
    viteProc = undefined;
  }
  try {
    await exec(adbBin(), ["reverse", "--remove", "tcp:1420"]);
  } catch {
    // best effort
  }
}
