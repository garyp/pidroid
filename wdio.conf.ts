// WebDriverIO configuration for Tauri WebDriver integration tests.
//
// These tests exercise the real Tauri desktop shell — real IPC, real WebView,
// real Rust backend — in contrast to the Playwright E2E suite which mocks the
// Tauri IPC layer. WebDriver runs at the OS-WebView level and can only be used
// with the compiled desktop binary, not with `npm run dev`.
//
// Platform support:
//   Linux  — requires `WebKitWebDriver` (webkit2gtk-4_1-webdriver package).
//             tauri-driver wraps it automatically.
//   Windows — requires Microsoft Edge Driver; tauri-driver wraps it.
//   macOS  — NOT supported by tauri-driver 2.0.6 (see README).
//   Android — NOT supported by tauri-driver (desktop-only).
//             For Android WebView tests use `npm run test:android` instead.
//
// Prerequisites:
//   1. Build the desktop app: `npm run build && cargo tauri build` (or the
//      dev binary: `cargo build --manifest-path src-tauri/Cargo.toml`).
//   2. Linux: install WebKitWebDriver (`webkit2gtk3-webdriver` on openSUSE,
//      `webkit2gtk-driver` on Debian/Ubuntu).
//   3. tauri-driver must be in PATH: `cargo install tauri-driver`.
//
// The tests use PIDROID_MOCK_LLM=1 and PIDROID_TEST_SEAM=1 so no real API
// key is needed and responses are fast canned SSE replies.

import { spawn } from "node:child_process";
import { resolve } from "node:path";
import { existsSync } from "node:fs";

// ── Environment ───────────────────────────────────────────────────────────────

// wdio always runs from the project root (where wdio.conf.ts lives).
const PROJECT_ROOT = process.cwd();

// The compiled Tauri binary. Default points at the debug build; override with
// PIDROID_APP_BINARY if you want to test a release build.
function resolveAppBinary(): string {
  if (process.env.PIDROID_APP_BINARY) return process.env.PIDROID_APP_BINARY;
  // Tauri outputs to src-tauri/target/debug/pi-droid (bundle name from tauri.conf.json)
  const candidates = [
    resolve(PROJECT_ROOT, "src-tauri/target/debug/pi-droid"),
    resolve(PROJECT_ROOT, "src-tauri/target/debug/pidroid"),
    resolve(PROJECT_ROOT, "src-tauri/target/debug/PiDroid"),
  ];
  const found = candidates.find(existsSync);
  if (!found) {
    throw new Error(
      [
        "Tauri desktop binary not found. Build it first:",
        "  cargo build --manifest-path src-tauri/Cargo.toml",
        `Searched: ${candidates.join(", ")}`,
      ].join("\n"),
    );
  }
  return found;
}

// ── tauri-driver lifecycle ────────────────────────────────────────────────────

const TAURI_DRIVER_PORT = 4444;
const TAURI_DRIVER_NATIVE_PORT = 4445;

let tauriDriverProc: ReturnType<typeof spawn> | undefined;

function startTauriDriver(): void {
  const tauriDriverBin =
    process.env.TAURI_DRIVER_BIN ??
    resolve(process.env.HOME ?? "~", ".cargo/bin/tauri-driver");

  if (!existsSync(tauriDriverBin)) {
    throw new Error(
      [
        `tauri-driver not found at ${tauriDriverBin}.`,
        "Install it with: cargo install tauri-driver",
        "Or set TAURI_DRIVER_BIN to the full path.",
      ].join("\n"),
    );
  }

  tauriDriverProc = spawn(
    tauriDriverBin,
    [
      "--port", String(TAURI_DRIVER_PORT),
      "--native-port", String(TAURI_DRIVER_NATIVE_PORT),
    ],
    {
      stdio: "pipe",
      env: {
        ...process.env,
        // Ensure the mock LLM and test seam flags propagate to the app
        // process that tauri-driver launches.
        PIDROID_MOCK_LLM: "1",
        PIDROID_TEST_SEAM: "1",
      },
    },
  );

  tauriDriverProc.stdout?.on("data", (d: Buffer) => {
    process.stdout.write(`[tauri-driver] ${d.toString()}`);
  });
  tauriDriverProc.stderr?.on("data", (d: Buffer) => {
    process.stderr.write(`[tauri-driver] ${d.toString()}`);
  });
  tauriDriverProc.on("exit", (code, signal) => {
    if (code !== 0 && code !== null) {
      console.error(`[tauri-driver] exited with code ${code ?? signal}`);
    }
    tauriDriverProc = undefined;
  });
}

function stopTauriDriver(): void {
  if (tauriDriverProc) {
    tauriDriverProc.kill("SIGTERM");
    tauriDriverProc = undefined;
  }
}

// ── WebDriverIO config ────────────────────────────────────────────────────────

// WebdriverIO.Config = Options.Testrunner & Capabilities.WithRequestedTestrunnerCapabilities
// (declared as an augmentable interface in @wdio/types/build/index.d.ts)
export const config: WebdriverIO.Config = {
  runner: "local",
  framework: "mocha",
  specs: ["./tests/webdriver/**/*.spec.ts"],
  maxInstances: 1, // WebDriver tests must be serialized; one app instance at a time.
  // wdio v9 uses tsx for TypeScript compilation. Point it at the webdriver-
  // specific tsconfig so @wdio/globals/types are in scope.
  tsConfigPath: "./tsconfig.webdriver.json",
  capabilities: [
    // tauri-driver wraps WebKitWebDriver (Linux) or Edge Driver (Windows).
    // "tauri:options" is a Tauri-specific vendor extension not in @wdio/types;
    // cast to suppress the unknown property error.
    {
      browserName: "wry",
      "tauri:options": { application: resolveAppBinary() },
    } as unknown as WebdriverIO.Capabilities,
  ],
  hostname: "localhost",
  port: TAURI_DRIVER_PORT,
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

  // Start tauri-driver before the suite, stop it after.
  onPrepare(): void {
    startTauriDriver();
    // Give tauri-driver a moment to bind its port before WebDriverIO connects.
    // A fixed sleep is acceptable here because tauri-driver is local; 1s is
    // very generous. A proper healthcheck would require polling the WebDriver
    // endpoint, which wdio does automatically via connectionRetryCount.
  },

  onComplete(): void {
    stopTauriDriver();
  },
};
