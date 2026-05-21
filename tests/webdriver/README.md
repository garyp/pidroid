# Tauri WebDriver Integration Tests

This directory contains WebDriver integration tests that exercise the real Tauri
desktop shell: real WebView, real Tauri IPC, real Rust backend. Unlike the
Playwright E2E suite (`tests/e2e/`), these tests run against a compiled binary
and no Tauri IPC layer is mocked.

## Platform support

| Platform | Status | Native driver |
|---|---|---|
| Linux | Supported | `WebKitWebDriver` (webkit2gtk), connect-to-target mode |
| Windows | Supported | Microsoft Edge Driver (msedgedriver), connect-to-target mode |
| macOS | Not supported | No Tauri/Wry inspector-server support on macOS |
| Android | Not supported | Use `npm run test:android` instead |

## Prerequisites

**Architecture:** The test suite uses the "connect-to-target" approach rather
than `tauri-driver`. The Tauri app is launched with
`WEBKIT_INSPECTOR_SERVER=<host>:<port>` and `TAURI_WEBVIEW_AUTOMATION=true`;
then `WebKitWebDriver --target=<host>:<port>` connects to the existing
inspector session. This approach is used because Tauri/Wry apps do not
implement the `--automation` flag protocol that ChromeDriver/GeckoDriver
expect, so `tauri-driver`'s "launch binary" path does not work.

### Easiest: local container loop

```sh
npm run test:webdriver:local
```

This uses Podman (or Docker) to spin up an Ubuntu 24.04 container that mirrors
the CI environment exactly. No host-side WebKitWebDriver install needed. See
the [Local loop](#local-loop-opensuse--any-non-ubuntu-host) section below for
details.

### Manual host setup (Ubuntu/Debian only)

On openSUSE (and other hosts where `webkit2gtk-driver` is not packaged), use
the container loop above. On Debian/Ubuntu:

#### 1. Install WebKitWebDriver

```sh
sudo apt-get install webkit2gtk-driver
```

Verify it is in PATH:

```sh
WebKitWebDriver --version
```

#### 2. Build the Tauri desktop binary

```sh
# Debug build (fastest; recommended for local testing):
cargo build --manifest-path src-tauri/Cargo.toml
```

The `wdio.conf.ts` looks for the binary at
`src-tauri/target/debug/pi-droid` (or `pidroid`, `PiDroid`). Override with:

```sh
PIDROID_APP_BINARY=/path/to/binary npm run test:webdriver
```

#### 3. Run

```sh
npm run test:webdriver
```

`scripts/run-webdriver.sh` launches the app with the inspector server env
vars set, starts `WebKitWebDriver --target=...`, runs `wdio`, and tears down
on exit — so you do not need to start WebKitWebDriver manually.

---

### Previous approach (no longer used): tauri-driver

`tauri-driver` was used during initial project setup but was abandoned (commit
`df09c6d`) because Tauri/Wry apps do not implement the WebDriver "launch via
`--automation`" protocol. The current architecture (connect-to-target via
`WebKitWebDriver --target`) is more reliable and matches CI exactly. Do not
reinstall `tauri-driver`.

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

The WebDriver tests target the desktop Tauri shell (Linux/Windows). The
"connect-to-target" architecture relies on `WEBKIT_INSPECTOR_SERVER` (a
WebKitGTK environment variable) which has no Android equivalent.

The existing `tests/android/` suite uses a custom ADB + CDP harness that talks
directly to the Android WebView's DevTools socket. That suite already covers:
- Real Android WebView boot
- Pi RPC round-trip through the real Tauri IPC layer
- Bash tool execution

For Android tests use `npm run test:android` instead.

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
