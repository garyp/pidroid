/**
 * Desktop app harness: launches the REAL Tauri binary under WebDriver and
 * hands the spec a driver session pointed at the app's own WebView.
 *
 * ── Why WebDriver and not Playwright ─────────────────────────────────────
 * Tauri on Linux renders in WebKitGTK, which exposes no CDP endpoint, so
 * Playwright cannot attach to it at all (that is why tests/e2e/ runs plain
 * `vite` in Chromium against a MOCKED Tauri IPC bridge — a real engine is
 * out of reach there by construction). The sanctioned Tauri route is
 * `tauri-driver`, a small proxy that rewrites `tauri:options` capabilities
 * into `webkitgtk:browserOptions` and forwards to the system
 * `WebKitWebDriver`, which then launches our binary with
 * `TAURI_WEBVIEW_AUTOMATION=true` so wry allows the automation session.
 *
 * ── What this buys that no other suite has ───────────────────────────────
 * `src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs` constructs a
 * REAL `LlamaCppEngine` on desktop (only `Runtime::LitertLm` reports
 * UNSUPPORTED_PLATFORM there — LiteRT-LM is Kotlin, Android-only). So this
 * is the one place outside an Android emulator where UI → agent worker →
 * real Tauri IPC → real llama.cpp can run end to end.
 *
 * ── Isolation ────────────────────────────────────────────────────────────
 * Each run gets a fresh HOME (+ XDG_*), which relocates BOTH Tauri's
 * `app_data_dir()` (so the downloads root, and with it the model slot, is
 * per-run) and WebKitGTK's own storage (so OPFS sessions never leak between
 * runs). The env is set on the tauri-driver process and inherited by
 * WebKitWebDriver and, through it, by the app.
 */
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { WebDriverSession, waitFor } from "./webdriver";

/** Built by `npm run test:desktop:build` (`cargo build --bin pidroid`; the
 * frontend is served live by the suite's Vite dev server, not built in). */
export const APP_BINARY = resolve(process.cwd(), "src-tauri/target/debug/pidroid");

const DRIVER_PORT = Number(process.env["PIDROID_TAURI_DRIVER_PORT"] ?? 4444);
const NATIVE_DRIVER_PORT = Number(process.env["PIDROID_WEBKIT_DRIVER_PORT"] ?? 4445);

export interface DesktopApp {
  readonly driver: WebDriverSession;
  /** The per-run HOME the app is running under. */
  readonly home: string;
  /** Kills the app, the drivers, and removes the per-run HOME. */
  stop(): Promise<void>;
}

function assertPrereqs(): void {
  if (!process.env["DISPLAY"]) {
    throw new Error(
      "DISPLAY is unset — the desktop suite drives a real WebKitGTK window. " +
        "Run it as `xvfb-run -a npm run test:desktop:run` (this is what " +
        "`npm run test:desktop` does).",
    );
  }
  if (!existsSync(APP_BINARY)) {
    throw new Error(
      `Tauri binary not found at ${APP_BINARY} — run \`npm run test:desktop:build\` first.`,
    );
  }
}

/**
 * Fails loudly if anything is ALREADY answering on the driver port.
 *
 * The ports are fixed (`fileParallelism: false` means one app at a time), so a
 * stale `tauri-driver` left by a killed run would answer `/status` before ours
 * had even bound, and the suite would silently drive someone else's process —
 * the same class of "connected to the wrong server" bug `--strictPort` guards
 * against for Vite in global-setup.ts. Checked before the spawn, because
 * afterwards the two are indistinguishable.
 */
async function assertPortFree(baseUrl: string, port: number): Promise<void> {
  const res = await fetch(`${baseUrl}/status`, { signal: AbortSignal.timeout(1_000) }).catch(
    () => null,
  );
  if (res !== null) {
    throw new Error(
      `something is already listening on ${baseUrl} (port ${port}) and answering WebDriver ` +
        `/status — most likely a stale tauri-driver from a killed run. Kill it ` +
        `(\`pkill -f tauri-driver\`) or set PIDROID_TAURI_DRIVER_PORT / ` +
        `PIDROID_WEBKIT_DRIVER_PORT to a free pair.`,
    );
  }
}

/** tauri-driver has no readiness signal; poll its HTTP port instead. */
async function waitForDriver(baseUrl: string, proc: ChildProcess): Promise<void> {
  await waitFor(
    async () => {
      if (proc.exitCode !== null) {
        throw new Error(`tauri-driver exited early with code ${proc.exitCode}`);
      }
      // /status is the one endpoint that needs no session. `assertPortFree`
      // ran before the spawn, so anything answering here now is ours.
      const res = await fetch(`${baseUrl}/status`, {
        signal: AbortSignal.timeout(2_000),
      }).catch(() => null);
      return res !== null;
    },
    `tauri-driver to listen on ${baseUrl}`,
    30_000,
    200,
  );
}

/**
 * Waits for React to mount AND the agent worker to come up.
 *
 * Two markers, because they fail differently:
 *  - `#root` having ANY content means main.tsx's module graph executed;
 *  - it not saying "Booting agent…" means the Pi RPC client exists (the same
 *    marker tests/e2e/fixtures/setup.ts waits on).
 *
 * RELOAD-ON-STALL is load-bearing, not defensive padding. The app window
 * opens within a second of `cargo build`-fresh Vite starting, i.e. while Vite
 * is still pre-bundling deps. A module in main.tsx's graph that 504s during
 * that window aborts instantiation of the WHOLE graph — no execution, no
 * visible error, an empty `#root` forever, because nothing reloads the page
 * (the Playwright suite never sees this: `page.goto` runs long after its
 * webServer is warm). Reloading is what turns that into a retry.
 */
async function waitForBoot(driver: WebDriverSession): Promise<void> {
  const attempts = 6;
  for (let attempt = 0; attempt < attempts; attempt++) {
    try {
      await waitFor(
        () =>
          driver.execute<boolean>(
            `const root = document.getElementById("root");
             return !!root && !!root.textContent && !root.textContent.includes("Booting agent");`,
          ),
        "the agent worker to boot",
        attempt === 0 ? 20_000 : 40_000,
      );
      return;
    } catch (err) {
      if (attempt === attempts - 1) throw err;
      await driver.refresh();
      await driver.switchToTopFrame();
    }
  }
}

/**
 * Boots the app and waits for the agent worker to come up.
 */
export async function startApp(opts: { waitForBoot?: boolean } = {}): Promise<DesktopApp> {
  assertPrereqs();

  const baseUrl = `http://127.0.0.1:${DRIVER_PORT}`;
  await assertPortFree(baseUrl, DRIVER_PORT);

  const home = mkdtempSync(join(tmpdir(), "pidroid-desktop-"));

  const driverProc = spawn(
    "tauri-driver",
    [`--port=${DRIVER_PORT}`, `--native-port=${NATIVE_DRIVER_PORT}`],
    {
      stdio: ["ignore", "inherit", "inherit"],
      env: {
        ...process.env,
        HOME: home,
        XDG_DATA_HOME: join(home, ".local/share"),
        XDG_CONFIG_HOME: join(home, ".config"),
        XDG_CACHE_HOME: join(home, ".cache"),
        // WebKitGTK's DMABUF renderer needs GPU bits Xvfb does not provide;
        // without this the web process crashes on startup under xvfb.
        WEBKIT_DISABLE_DMABUF_RENDERER: "1",
        WEBKIT_DISABLE_COMPOSITING_MODE: "1",
      },
    },
  );

  let driver: WebDriverSession | undefined;
  const stop = async (): Promise<void> => {
    if (driver) await driver.close();
    driverProc.kill("SIGTERM");
    await new Promise((r) => setTimeout(r, 500));
    if (driverProc.exitCode === null) driverProc.kill("SIGKILL");
    rmSync(home, { recursive: true, force: true });
  };

  try {
    await waitForDriver(baseUrl, driverProc);
    driver = await WebDriverSession.create(baseUrl, {
      "tauri:options": { application: APP_BINARY },
    });
    // wry navigates off `about:blank` shortly after the session opens; wait
    // for the app's own origin before touching the page (see
    // `switchToTopFrame`'s doc comment for what happens if you don't).
    await waitFor(
      async () => !(await driver!.url()).startsWith("about:"),
      "the app window to navigate to its own origin",
      60_000,
    );
    await driver.switchToTopFrame();

    if (opts.waitForBoot !== false) await waitForBoot(driver);
    return { driver, home, stop };
  } catch (err) {
    await stop();
    throw err;
  }
}

/** Global the plugin's guest-js bindings are stashed under, page-side. */
export const GUEST_MODULE_GLOBAL = "window.__pidroidLocalLlmGuest";

/**
 * Imports the local-llm plugin's REAL guest-js bindings into the app's page
 * and stashes them on `window`.
 *
 * Uses the dev server's own TypeScript transform (`import("/src-tauri/…​/index.ts")`)
 * rather than tests/android/helpers/guest-module.ts's esbuild pre-bundle: the
 * Android APK has no dev server to transform TS for it, this harness does.
 * Either way the point is the same — the spec drives the SHIPPING bindings
 * (their `Channel` wiring, their command names, their argument shapes), not a
 * re-implementation of them that could drift.
 */
export async function loadGuestModule(driver: WebDriverSession): Promise<void> {
  const result = await driver.executeAsync<string>(
    `const done = arguments[0];
     import("/src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts").then(
       (m) => { ${GUEST_MODULE_GLOBAL} = m; done("ok:" + Object.keys(m).sort().join(",")); },
       (e) => done("ERR:" + (e && e.stack ? e.stack : String(e))),
     );`,
  );
  if (result.startsWith("ERR:")) {
    throw new Error(`could not import the local-llm guest-js bindings into the page: ${result}`);
  }
  for (const name of ["loadModel", "generate", "cancelGeneration", "status", "unloadModel"]) {
    if (!result.includes(name)) {
      throw new Error(`guest-js module loaded but is missing "${name}" — got ${result}`);
    }
  }
}

/**
 * Calls a Tauri command from the page, through the app's REAL IPC bridge.
 * Used by the specs to read plugin state (`plugin:local-llm|status`,
 * `plugin:file-downloader|get_downloads_root`) — never to substitute for
 * what the app itself does.
 */
export async function invokeInApp<T>(
  driver: WebDriverSession,
  cmd: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  const result = await driver.executeAsync<{ ok: true; value: T } | { ok: false; error: string }>(
    `const [cmd, args, done] = arguments;
     window.__TAURI_INTERNALS__.invoke(cmd, args).then(
       (value) => done({ ok: true, value }),
       (error) => done({ ok: false, error: String(error) }),
     );`,
    [cmd, args],
  );
  if (!result.ok) throw new Error(`invoke("${cmd}") rejected: ${result.error}`);
  return result.value;
}
