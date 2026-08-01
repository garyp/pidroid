// Global setup for the DESKTOP end-to-end suite.
//
// Serves the frontend the same way tests/android/global-setup.ts does: a real
// Vite dev server on port 1420, which the DEBUG desktop binary loads from
// (`tauri.conf.json`'s `build.devUrl`). A debug `cargo build` produces a
// dev-mode binary — the `custom-protocol` feature that would embed
// `frontendDist` instead is a release-build concern — so a dev server is not
// a shortcut here, it is what a debug binary needs in order to show a UI at
// all.
//
// Deliberately spawned WITHOUT PIDROID_MOCK_LLM: this suite exists to drive
// the REAL llama.cpp engine, and that flag would swap the worker's
// `./llm-fetch` for the canned-SSE stub. (It would not actually intercept the
// on-device provider — `local-model-provider.ts` goes through Tauri invoke,
// not `fetch` — but setting it would still be a lie about what this suite
// runs.) PIDROID_E2E is likewise unset, so the app uses the REAL shipping
// catalog, including the four `runtime: "llama-cpp"` GGUF entries this suite
// exercises.

import { spawn } from "node:child_process";
import { resolve } from "node:path";

const PORT = 1420;

let viteProc: ReturnType<typeof spawn> | undefined;
let viteExited = false;

/**
 * Kill Vite AND its esbuild service child. Same negative-pid trick (and same
 * hard-won reason) as tests/android/global-setup.ts's `killViteTree`: Vite is
 * spawned detached, so signalling the pid alone orphans the group and leaves
 * port 1420 held for the next run.
 */
function killViteTree(): void {
  const proc = viteProc;
  viteProc = undefined;
  if (!proc || proc.pid === undefined || proc.exitCode !== null) return;
  try {
    process.kill(-proc.pid, "SIGKILL");
  } catch {
    try {
      proc.kill("SIGKILL");
    } catch {
      /* already gone */
    }
  }
}

async function waitForServer(url: string, timeoutMs = 60_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    // Fail loudly if OUR Vite died: --strictPort makes it bail when the port
    // is already held, and a stale server from another run would otherwise
    // serve this suite silently.
    if (viteExited) {
      throw new Error(
        `Vite exited before serving ${url} — port ${PORT} is likely held by a stale dev ` +
          `server. Check with: ss -tlnp | grep :${PORT}`,
      );
    }
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(1_000) });
      if (r.ok) return;
    } catch {
      /* not up yet */
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Vite dev server did not respond at ${url} within ${timeoutMs}ms`);
}

export async function setup(): Promise<void> {
  const viteBin = resolve(process.cwd(), "node_modules/vite/bin/vite.js");
  viteProc = spawn(process.execPath, [viteBin, "--port", String(PORT), "--strictPort"], {
    cwd: process.cwd(),
    env: { ...process.env },
    stdio: "ignore",
    detached: true,
  });
  viteProc.once("exit", () => {
    viteExited = true;
  });
  process.once("SIGINT", killViteTree);
  process.once("SIGTERM", killViteTree);
  process.once("exit", killViteTree);

  await waitForServer(`http://localhost:${PORT}/`);
}

export async function teardown(): Promise<void> {
  killViteTree();
}
