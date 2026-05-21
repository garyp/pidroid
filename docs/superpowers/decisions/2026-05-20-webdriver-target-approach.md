# Decision: WebDriver via `--target` (connect to running app) — not tauri-driver launch

**Status:** Accepted (2026-05-20)
**Commit:** `df09c6d`
**Related:** `.github/workflows/webdriver.yml`, `tests/webdriver/`

## Context

Phase 6 Task 9 adds a WebDriver-based integration test suite for the Linux desktop build. The standard Tauri approach uses `tauri-driver`, which wraps `WebKitWebDriver` and passes `tauri:options.application` (the binary path). The initial implementation (`16989d0`) used this approach.

## The problem with tauri-driver

`tauri-driver` converts `tauri:options.application` to `webkitgtk:browserOptions.binary`, which tells WebKitWebDriver to **launch** the binary and wait for it to handle the `--automation` flag. Tauri/Wry apps do not implement this protocol. The automation handshake never completed and session creation failed with "Failed to match capabilities."

Root cause: WebKitWebDriver's "launch binary" path requires the browser to register on WebKit's inspector back-channel (which WebKitWebDriver started). Wry's `set_allows_automation()` registers the context via the D-Bus session bus — a different mechanism triggered by a pre-existing inspector connection, not the `--automation` launch flag.

## Decision

Drop `tauri-driver`. Use `--target` instead:

1. Start the Tauri app with `WEBKIT_INSPECTOR_SERVER=127.0.0.1:9222` and `TAURI_WEBVIEW_AUTOMATION=true`. This opens the WebKit remote-inspector server.
2. Start `WebKitWebDriver` with `--target=127.0.0.1:9222` — connect to the **already-running** app's inspector rather than launching a new browser.
3. `wdio` connects directly to WebKitWebDriver on port 4445.
4. Build the binary with the `tauri/custom-protocol` feature so the frontend is embedded (not loaded from a Vite dev server).
5. Wrap container commands with `dbus-run-session` for the D-Bus session bus that WebKit's automation protocol requires.

The WebDriver E2E suite is a desktop-only workflow; Android testing continues to use the existing CDP/`evaluateInTarget` approach in `tests/android/`.

## Consequences

**Positive:**
- Session creation works (`sessionId` returned with `browserName=wry`).
- No dependency on `tauri-driver`, which was failing silently due to the `--automation` gap.
- `--target` is the documented WebKitWebDriver mode for connecting to existing inspector servers.

**Negative:**
- Two-process startup (app + WebKitWebDriver) must be sequenced. The app must expose its inspector before WebKitWebDriver connects. `waitForHttp` polling handles this.
- `WEBKIT_INSPECTOR_SERVER` must not be set in production builds — it is only set by the webdriver workflow script.
- Container setup requires `dbus-run-session`, `Xvfb`, and `WebKitWebDriver` to be installed alongside the Tauri Linux deps.

## Why not Playwright/Selenium

Playwright does not support `WKWebView`/WebKitGTK as a browser. Selenium requires a WebDriver backend, which for WebKitGTK is `WebKitWebDriver` — same as this approach but with more layers. Direct `wdio` + WebKitWebDriver is the thinnest working stack.
