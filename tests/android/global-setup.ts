// Vitest globalSetup for the Android emulator suite.
//
// Responsibilities:
//   - Spawn a Vite dev server with PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1
//     so the LLM mock alias and the window.__pidroidTest seam are baked into
//     the served bundle.
//   - adb reverse tcp:1420 → 1420 so the emulator's WebView can reach
//     the host's Vite server at http://localhost:1420.
//   - Generate tests/android/fixtures/download-1mb.bin once (if missing) —
//     the file-downloader spec fetches it through Vite's `/@fs/<abs-path>`
//     raw-file serving (no vite.config.ts change needed; Vite serves any
//     file under the project root that way by default) and compares its
//     downloaded sha256 against a host-side hash of this same file.
//   - Tear it all down at the end of the suite.
//
// The debug-mode APK (built with `tauri android build --debug`) expects a
// live dev server. We can't use a release APK because Wry only exposes
// WebView CDP (`setWebContentsDebuggingEnabled(true)`) in debug builds —
// without CDP the test harness has no way to introspect the page.

import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import {
  adbBin,
  forceStopApp,
  forwardWebViewCdp,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

const exec = promisify(execFile);

const PORT = 1420;

/** Absolute path to the 1 MB download fixture — also used by file-downloader.spec.ts. */
export const DOWNLOAD_FIXTURE_PATH = resolve(
  process.cwd(),
  "tests/android/fixtures/download-1mb.bin",
);

/**
 * Write a deterministic-per-run-but-not-committed ~1 MB fixture once. Not
 * committed (see .gitignore) — regenerated here on demand so a fresh
 * checkout doesn't need a binary blob in git history. Content doesn't need
 * to be reproducible across runs (the spec always hashes whatever is on
 * disk right before it downloads it), so plain crypto.randomBytes is fine
 * and — being high-entropy — makes any truncation/corruption bug in the
 * download path immediately visible as a hash mismatch.
 */
async function ensureDownloadFixture(): Promise<void> {
  if (existsSync(DOWNLOAD_FIXTURE_PATH)) return;
  await mkdir(dirname(DOWNLOAD_FIXTURE_PATH), { recursive: true });
  await writeFile(DOWNLOAD_FIXTURE_PATH, randomBytes(1_000_000));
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

  // 0. Generate the file-downloader spec's 1 MB fixture once, before Vite
  //    starts (nothing depends on ordering relative to Vite here — it's a
  //    plain file on disk Vite will pick up on request regardless of when
  //    it was written).
  await ensureDownloadFixture();

  // 1. Spawn `vite` directly (not via `npm run dev` which spawns under bash;
  //    we want fine-grained control over the lifetime). PIDROID_MOCK_LLM=1
  //    activates the llm-fetch swap; PIDROID_TEST_SEAM=1 exposes
  //    window.__pidroidTest for credential helpers. PIDROID_TEST_FIXTURES=1
  //    registers vite.config.ts's dev-server-only /test-fixtures/* endpoints
  //    (large deterministic body + same-origin redirect) that
  //    javascript-fetch.spec.ts's on-device streaming/abort/redirect specs
  //    fetch through the adb-reverse loopback below.
  viteProc = spawn("npx", ["vite", "--port", String(PORT), "--strictPort"], {
    cwd: process.cwd(),
    env: { ...process.env, PIDROID_MOCK_LLM: "1", PIDROID_TEST_SEAM: "1", PIDROID_TEST_FIXTURES: "1" },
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

  // 4. Warm-up boot. Android dexopts freshly installed APKs (the app and, in
  //    CI, the just-installed WebView 148) in the background on first use; on
  //    a cold CI runner that I/O storm can keep the WebView's devtools socket
  //    from appearing for many minutes, burning per-test budgets one timeout
  //    at a time (nightly runs #66/#69 lost ~28 min of the suite to this
  //    before the emulator stabilised). Boot the app once with a generous
  //    budget OUTSIDE any test's timeout, then force-stop. On a warm machine
  //    the socket appears in a couple of seconds, so local runs barely notice.
  try {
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
      { timeoutMs: 300_000, pollMs: 1_000, label: "warm-up boot CDP socket" },
    );
  } catch (err) {
    // Don't fail the whole suite from setup — the specs' own CDP retries
    // produce better-attributed failures if the emulator is truly broken.
    console.warn(`[global-setup] warm-up boot: ${String(err)} — continuing`);
  } finally {
    await removeAllForwards();
    await forceStopApp().catch(() => undefined);
  }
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
