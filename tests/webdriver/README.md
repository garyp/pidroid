# Tauri WebDriver Integration Tests

This directory contains WebDriver integration tests that exercise the real Tauri
desktop shell: real WebView, real Tauri IPC, real Rust backend. Unlike the
Playwright E2E suite (`tests/e2e/`), these tests run against a compiled binary
and no Tauri IPC layer is mocked.

## Platform support

| Platform | Status | Native driver |
|---|---|---|
| Linux | Supported | `WebKitWebDriver` (webkit2gtk) |
| Windows | Supported | Microsoft Edge Driver (msedgedriver) |
| macOS | Not supported | tauri-driver 2.0.6 does not support macOS |
| Android | Not supported | tauri-driver is desktop-only |

For Android WebView tests use `npm run test:android` instead.

## Prerequisites

### 1. Install tauri-driver

```sh
cargo install tauri-driver
# Installed version: 2.0.6
```

Verify it is in PATH (or export TAURI_DRIVER_BIN to its full path):

```sh
~/.cargo/bin/tauri-driver --help
```

### 2. Install WebKitWebDriver (Linux only)

On openSUSE:

```sh
sudo zypper install webkit2gtk3-webdriver
```

On Debian/Ubuntu:

```sh
sudo apt-get install webkit2gtk-driver
```

On Windows the Edge Driver is used automatically. No separate install needed.

### 3. Build the Tauri desktop binary

The WebDriver tests require a compiled binary (not the Vite dev server).

```sh
# Debug build (fastest; recommended for local testing):
cargo build --manifest-path src-tauri/Cargo.toml

# Or a full Tauri debug bundle:
npm run build && npx tauri build --debug
```

The `wdio.conf.ts` looks for the binary at
`src-tauri/target/debug/pi-droid` (or `pidroid`, `PiDroid`). Override with:

```sh
PIDROID_APP_BINARY=/path/to/binary npm run test:webdriver
```

### 4. Run

```sh
npm run test:webdriver
```

This script (`scripts/run-webdriver.sh`) starts `tauri-driver`, runs `wdio`,
and tears down on exit — so you do not need to start tauri-driver manually.

## What the tests cover

`happy-path.spec.ts` exercises the full user journey on the real desktop shell:

1. App launches → four tabs render (Chat, Sessions, Settings, Diagnostics)
2. Agent worker boots and status shows "ready"
3. Tab navigation: Chat → Settings → Chat, Chat → Sessions → Chat
4. Chat flow: type message → click Send → user message echoes → mock LLM
   response arrives → status returns to "ready"

The LLM is mocked via `PIDROID_MOCK_LLM=1` (the `llm-fetch-mock.ts` canned
SSE stub). No API key is needed. `PIDROID_TEST_SEAM=1` exposes
`window.__pidroidTest` in case future tests need it.

## Why not Android?

`tauri-driver` v2.0.6 is desktop-only. It wraps `WebKitWebDriver` on Linux and
Edge Driver on Windows; the Android code path does not exist in the crate.

The existing `tests/android/` suite uses a custom ADB + CDP harness that talks
directly to the Android WebView's DevTools socket. That suite already covers:
- Real Android WebView boot
- Pi RPC round-trip through the real Tauri IPC proxy
- Bash tool execution

If `tauri-driver` gains Android support in a future release, the
`happy-path.spec.ts` tests should work with minimal changes (capability tweak
only) because the UI is identical across platforms.

## CI

WebDriver tests are slow and require a display server and a compiled binary.
They run in a **manual-trigger-only** GitHub Actions workflow:
`.github/workflows/webdriver.yml` (`workflow_dispatch`).

They are intentionally **not** part of the fast CI suite (`ci.yml`) so every PR
does not block on a full Tauri build + WebKitWebDriver setup.
