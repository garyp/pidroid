// WebDriverIO configuration for Tauri WebDriver integration tests.
//
// These tests exercise the real Tauri desktop shell — real IPC, real WebView,
// real Rust backend — in contrast to the Playwright E2E suite which mocks the
// Tauri IPC layer. WebDriver runs at the OS-WebView level and can only be used
// with the compiled desktop binary, not with `npm run dev`.
//
// Platform support:
//   Linux  — requires `WebKitWebDriver` (webkit2gtk-4_1-webdriver package).
//             We use the "connect to target" mode rather than the "launch
//             binary" mode:  the Tauri app is launched with
//             WEBKIT_INSPECTOR_SERVER=127.0.0.1:<PORT>, and WebKitWebDriver is
//             started with --target=127.0.0.1:<PORT> so it connects to the
//             already-running WebKit inspector rather than spawning its own
//             browser.  This is required because the "launch binary" path in
//             WebKitWebDriver only works for binaries that handle the
//             --automation flag the way MiniBrowser does; Tauri/Wry apps do
//             not implement that protocol.
//   Windows — requires Microsoft Edge Driver; tauri-driver wraps it.
//   macOS  — NOT supported by tauri-driver 2.0.6 (see README).
//   Android — NOT supported by tauri-driver (desktop-only).
//             For Android WebView tests use `npm run test:android` instead.
//
// Prerequisites:
//   1. Build the desktop app with the custom-protocol feature so the frontend
//      is embedded (no Vite dev server needed):
//        npm run build && cargo build --manifest-path src-tauri/Cargo.toml \
//          --features tauri/custom-protocol
//      The container script (scripts/run-webdriver-in-container.sh) does this.
//   2. Linux: install WebKitWebDriver (`webkit2gtk3-webdriver` on openSUSE,
//      `webkit2gtk-driver` on Debian/Ubuntu).
//   3. A D-Bus session bus must be running (the container entrypoint wraps
//      commands with `dbus-run-session` for this).
//
// The tests use PIDROID_MOCK_LLM=1 and PIDROID_TEST_SEAM=1 so no real API
// key is needed and responses are fast canned SSE replies.

import { spawn } from "node:child_process";
import { connect } from "node:net";
import { resolve } from "node:path";
import { existsSync } from "node:fs";

// ── Environment ───────────────────────────────────────────────────────────────

// wdio always runs from the project root (where wdio.conf.ts lives).
const PROJECT_ROOT = process.cwd();

// The compiled Tauri binary. Must be built with the tauri/custom-protocol
// feature so the frontend is embedded (not loaded from a Vite dev server).
// Override with PIDROID_APP_BINARY if you want to test a specific build.
function resolveAppBinary(): string {
  if (process.env.PIDROID_APP_BINARY) return process.env.PIDROID_APP_BINARY;
  // Tauri outputs to src-tauri/target/debug/<productName lowercased>
  const candidates = [
    resolve(PROJECT_ROOT, "src-tauri/target/debug/pidroid"),
    resolve(PROJECT_ROOT, "src-tauri/target/debug/pi-droid"),
    resolve(PROJECT_ROOT, "src-tauri/target/debug/PiDroid"),
  ];
  const found = candidates.find(existsSync);
  if (!found) {
    throw new Error(
      [
        "Tauri desktop binary not found. Build it first:",
        "  npm run build",
        "  cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol",
        `Searched: ${candidates.join(", ")}`,
      ].join("\n"),
    );
  }
  return found;
}

// ── Process lifecycle ─────────────────────────────────────────────────────────

// Port on which the Tauri app's WebKit remote inspector listens.
// WebKitWebDriver connects to this port via --target.
const WEBKIT_INSPECTOR_PORT = parseInt(
  process.env.WEBKIT_INSPECTOR_PORT ?? "9222",
  10,
);

// Port on which WebKitWebDriver listens (wdio connects here directly).
const WEBKITWEBDRIVER_PORT = parseInt(
  process.env.WEBKITWEBDRIVER_PORT ?? "4445",
  10,
);

let appProc: ReturnType<typeof spawn> | undefined;
let wdProc: ReturnType<typeof spawn> | undefined;

// ── Cleanup handlers ──────────────────────────────────────────────────────────
// Ensure child processes are killed on Ctrl+C, SIGTERM, or normal exit so
// they don't orphan the inspector port (:9222) and block subsequent runs.
// Both stop functions are synchronous (just SIGTERM + null the ref) so they
// are safe to call from the `exit` handler.

function stopAll(): void {
  stopWebKitWebDriver();
  stopApp();
}

process.on("SIGINT", () => {
  stopAll();
  process.exit(130); // conventional: 128 + SIGINT(2)
});

process.on("SIGTERM", () => {
  stopAll();
  process.exit(143); // conventional: 128 + SIGTERM(15)
});

process.on("exit", () => {
  // Synchronous-only: no awaits allowed here. stopApp / stopWebKitWebDriver
  // just call proc.kill("SIGTERM") which is synchronous.
  stopAll();
});

function startApp(): void {
  const appBinary = resolveAppBinary();
  appProc = spawn(appBinary, [], {
    stdio: "pipe",
    env: {
      ...process.env,
      // Enable WebKit remote inspector so WebKitWebDriver can connect.
      WEBKIT_INSPECTOR_SERVER: `127.0.0.1:${WEBKIT_INSPECTOR_PORT}`,
      // Enable WebKit automation mode in the Tauri/Wry WebContext.
      // Must be exactly "true" — tauri-runtime-wry checks for this string.
      TAURI_WEBVIEW_AUTOMATION: "true",
      // Propagate test-seam and mock-LLM flags to the app process.
      PIDROID_MOCK_LLM: "1",
      PIDROID_TEST_SEAM: "1",
    },
  });

  appProc.stdout?.on("data", (d: Buffer) => {
    process.stdout.write(`[pidroid] ${d.toString()}`);
  });
  appProc.stderr?.on("data", (d: Buffer) => {
    process.stderr.write(`[pidroid] ${d.toString()}`);
  });
  appProc.on("exit", (code, signal) => {
    if (code !== 0 && code !== null) {
      console.error(`[pidroid] exited with code ${code ?? signal}`);
    }
    appProc = undefined;
  });
}

function stopApp(): void {
  if (appProc) {
    appProc.kill("SIGTERM");
    appProc = undefined;
  }
}

function startWebKitWebDriver(): void {
  const wdBin =
    process.env.WEBKIT_WEBDRIVER_BIN ?? "WebKitWebDriver";

  wdProc = spawn(
    wdBin,
    [
      `--port=${WEBKITWEBDRIVER_PORT}`,
      "--host=127.0.0.1",
      // Connect to the inspector of the already-running Tauri app.
      // This avoids the "launch binary" code path in WebKitWebDriver that
      // requires the browser to handle the --automation flag (which Tauri
      // apps do not implement).
      `--target=127.0.0.1:${WEBKIT_INSPECTOR_PORT}`,
    ],
    { stdio: "pipe" },
  );

  wdProc.stdout?.on("data", (d: Buffer) => {
    process.stdout.write(`[WebKitWebDriver] ${d.toString()}`);
  });
  wdProc.stderr?.on("data", (d: Buffer) => {
    process.stderr.write(`[WebKitWebDriver] ${d.toString()}`);
  });
  wdProc.on("exit", (code, signal) => {
    if (code !== 0 && code !== null) {
      console.error(`[WebKitWebDriver] exited with code ${code ?? signal}`);
    }
    wdProc = undefined;
  });
}

function stopWebKitWebDriver(): void {
  if (wdProc) {
    wdProc.kill("SIGTERM");
    wdProc = undefined;
  }
}

// ── HTTP polling helper ───────────────────────────────────────────────────────

/**
 * Poll `url` with a 1-second per-request timeout until ANY HTTP response is
 * received (or until `timeoutMs` elapses). We accept any status (including
 * 404) because we're verifying the SERVER is bound, not that a specific
 * endpoint exists — WebKit's remote inspector and WebKitWebDriver expose
 * different URL surfaces, and a 404 from either is sufficient proof the
 * port is listening.
 *
 * Replaces the busy-wait sleeps that previously blocked the Node event loop
 * while child processes started up.
 */
/**
 * Poll a TCP port on 127.0.0.1 until something accepts a connection, or
 * until `timeoutMs` elapses. Used for protocols that aren't HTTP-compliant
 * (e.g. WebKit's remote inspector, which is WebSocket-only and reject plain
 * HTTP requests at the connection level).
 */
async function waitForTcp(port: number, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ok = await new Promise<boolean>((resolveProbe) => {
      const sock = connect({ host: "127.0.0.1", port });
      const done = (v: boolean): void => {
        sock.destroy();
        resolveProbe(v);
      };
      sock.once("connect", () => done(true));
      sock.once("error", () => done(false));
      sock.setTimeout(1_000, () => done(false));
    });
    if (ok) return;
    await new Promise<void>((r) => setTimeout(r, 200));
  }
  throw new Error(`Timed out after ${timeoutMs}ms waiting for TCP 127.0.0.1:${port}`);
}

async function waitForHttp(url: string, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      // Any response (including 4xx/5xx) means the server is bound. Only a
      // connection-level error (ECONNREFUSED / abort) means "not yet".
      await fetch(url, { signal: AbortSignal.timeout(1_000) });
      return;
    } catch {
      // Not ready yet — keep polling.
    }
    await new Promise<void>((r) => setTimeout(r, 200));
  }
  throw new Error(`Timed out after ${timeoutMs}ms waiting for ${url}`);
}

// ── WebDriverIO config ────────────────────────────────────────────────────────

export const config: WebdriverIO.Config = {
  runner: "local",
  framework: "mocha",
  specs: ["./tests/webdriver/**/*.spec.ts"],
  maxInstances: 1, // WebDriver tests must be serialized; one app instance at a time.
  // wdio v9 uses tsx for TypeScript compilation. Point it at the webdriver-
  // specific tsconfig so @wdio/globals/types are in scope.
  tsConfigPath: "./tsconfig.webdriver.json",
  capabilities: [
    // When using the --target approach (connecting to an existing WebKit
    // inspector), WebKitWebDriver matches any browser regardless of name.
    // The Tauri/Wry WebKit context reports browserName="wry" in the session
    // response, but the request must NOT include browserName (an empty string
    // is rejected; omitting the key entirely matches any available browser).
    {} as unknown as WebdriverIO.Capabilities,
  ],
  hostname: "localhost",
  port: WEBKITWEBDRIVER_PORT,
  path: "/",

  logLevel: "warn",
  bail: 0,
  waitforTimeout: 10_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: 3,

  reporters: [
    [
      "spec",
      {
        showPreface: false,
        realtimeReporting: true,
      },
    ],
  ],

  mochaOpts: {
    ui: "bdd",
    timeout: 60_000,
  },

  // Start the app and WebKitWebDriver before the suite, stop them after.
  // Order matters: the app must start first so its inspector server is up
  // before WebKitWebDriver tries to connect to it.
  async onPrepare(): Promise<void> {
    startApp();
    // Wait for the WebKit remote inspector to bind. We use a TCP-level
    // probe instead of HTTP because WebKitGTK's remote inspector serves
    // WebSocket-only on the inspector port and rejects plain HTTP GETs at
    // the connection level (no upgrade header → connection-reset). Earlier
    // attempts at HTTP polling either looked for a non-existent Chromium
    // /json/version endpoint or accepted any HTTP response, both of which
    // timed out because there's never an HTTP response at all.
    //
    // TCP-connect probe is the most reliable signal that the port is bound.
    await waitForTcp(WEBKIT_INSPECTOR_PORT, 30_000);

    startWebKitWebDriver();
    // WebKitWebDriver implements the W3C `/status` endpoint and IS HTTP-
    // compliant, so HTTP polling works here. waitForHttp accepts 4xx too,
    // so any response (including 404 if /status is unimplemented) means
    // the server is up.
    await waitForHttp(
      `http://127.0.0.1:${WEBKITWEBDRIVER_PORT}/status`,
      30_000,
    );
  },

  // Navigate to the app after WebDriver session creation.
  // WebKitGTK's WebDriver session creation issues a navigation to about:blank
  // as a W3C-spec preamble (§8.1 Create Session). The Tauri app initially
  // loads http://tauri.localhost/ but the session creation overwrites this with
  // the blank page. Without this hook every selector finds nothing.
  //
  // Fix B: wait for the React .status element (rendered by App.tsx immediately
  // when React mounts, before the worker finishes booting) rather than
  // body.innerText > 0. The body can be non-empty with native WebKit loading
  // indicators before React runs, causing a false positive that leaves the
  // subsequent 15s Step 2 window too short.
  //
  // Note: on macOS/iOS the scheme is tauri://localhost; on Linux/WebKitGTK it
  // is http://tauri.localhost/ — use the latter since this suite only runs on
  // Linux (see platform notes at the top of this file).
  async before(): Promise<void> {
    await browser.url('http://tauri.localhost/');
    // Wait for React to mount by targeting the .status element that App.tsx
    // renders unconditionally while client===null. 90s matches
    // WORKER_BOOT_TIMEOUT — the headless container is slower than the emulator.
    await browser.waitUntil(
      async () => {
        try {
          const statusExists = await $(".status").isExisting();
          if (statusExists) return true;
        } catch {
          // Element query can throw before the page is ready — retry.
        }
        try {
          // .status disappears once the worker boots and setClient() is called;
          // in that case the Chat tab renders instead.
          const chatTabExists = await $("button.tab=Chat").isExisting();
          return chatTabExists;
        } catch {
          return false;
        }
      },
      {
        timeout: 90_000,
        timeoutMsg: "React did not mount: neither .status nor Chat tab appeared within 90s",
        interval: 500,
      },
    );
  },

  onComplete(): void {
    stopWebKitWebDriver();
    stopApp();
  },
};
