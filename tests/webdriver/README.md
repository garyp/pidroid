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

On openSUSE, `webkit2gtk3-webdriver` is not packaged. Use the
[local container loop](#local-loop-opensuse--any-non-ubuntu-host) instead.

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

## Local loop (openSUSE / any non-Ubuntu host)

On openSUSE (and any other host where `WebKitWebDriver` is not packaged),
use the podman-based local loop. It spins up an Ubuntu 24.04 container that
mirrors the CI environment exactly.

**Prerequisites:** podman or docker must be installed (no sudo needed with rootless podman).

```sh
npm run test:webdriver:local
```

What happens:

1. **Image build** (first run only, ~10 min): pulls Ubuntu 24.04, installs all
   system packages (`webkit2gtk-driver`, Xvfb, Tauri build deps), Node 24 via
   NodeSource, Rust stable via rustup, and `tauri-driver` via `cargo install`.
   Subsequent runs skip all of this thanks to layer cache.

2. **npm install**: uses the `pidroid-webdriver-npm` named volume for the npm
   package cache — fast after the first run.

3. **cargo build**: incremental build of the Tauri desktop binary. The
   `src-tauri/target/` directory lives inside the bind-mounted repo, so the
   build is incremental between container runs (~seconds after the first build).

4. **Test run**: starts Xvfb on `:99`, then runs `scripts/run-webdriver.sh`
   (same script used by CI).

Typical times after the first run: **~2 min** (incremental cargo + test run).

You can pass wdio args through:

```sh
npm run test:webdriver:local -- --spec tests/webdriver/happy-path.spec.ts
```

Named volumes (`pidroid-webdriver-cargo-vol`, `pidroid-webdriver-npm`) persist
between runs. The container is removed after each run (`--rm`). The image is
tagged `pidroid-webdriver:latest`; rebuilds are triggered automatically when
`docker/webdriver.Containerfile` changes.

## CI

WebDriver tests are slow and require a display server and a compiled binary.
They run in a **manual-trigger-only** GitHub Actions workflow:
`.github/workflows/webdriver.yml` (`workflow_dispatch`).

They are intentionally **not** part of the fast CI suite (`ci.yml`) so every PR
does not block on a full Tauri build + WebKitWebDriver setup.
