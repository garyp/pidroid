#!/usr/bin/env bash
# run-webdriver.sh — run the WebDriverIO test suite
#
# Runs `npx wdio`. The Tauri app and WebKitWebDriver are both spawned by
# wdio.conf.ts's onPrepare/onComplete hooks so their lifecycles are tied to
# wdio's own lifecycle.
#
# Usage:
#   ./scripts/run-webdriver.sh [wdio-args...]
#
# Environment variables:
#   PIDROID_APP_BINARY       Path to the compiled Tauri binary (optional;
#                            wdio.conf.ts auto-detects src-tauri/target/debug/)
#   WEBKIT_WEBDRIVER_BIN     Path to WebKitWebDriver binary
#                            (default: WebKitWebDriver in PATH)
#   WEBKIT_INSPECTOR_PORT    Port for the WebKit remote inspector
#                            (default: 9222)
#   WEBKITWEBDRIVER_PORT     Port that WebKitWebDriver listens on
#                            (default: 4445)
#
# Prerequisites:
#   - WebKitWebDriver installed (Linux only, webkit2gtk-driver package)
#   - Tauri desktop binary built with the custom-protocol feature so the
#     frontend is embedded (not loaded from a Vite dev server):
#       npm run build
#       cargo build --manifest-path src-tauri/Cargo.toml \
#         --features tauri/custom-protocol
#   - A D-Bus session bus running (the container entrypoint handles this via
#     dbus-run-session; on a desktop host it is usually already running).

set -euo pipefail

# ── Validate prerequisites ──────────────────────────────────────────────────

WD_BIN="${WEBKIT_WEBDRIVER_BIN:-WebKitWebDriver}"
if ! command -v "$WD_BIN" >/dev/null 2>&1; then
  echo "ERROR: WebKitWebDriver not found (looked for '$WD_BIN' in PATH)" >&2
  echo "Install with: sudo apt-get install webkit2gtk-driver  (Debian/Ubuntu)" >&2
  echo "              sudo zypper install webkit2gtk3-webdriver  (openSUSE)" >&2
  echo "Or set WEBKIT_WEBDRIVER_BIN=/path/to/WebKitWebDriver" >&2
  exit 1
fi

# ── Run WebDriverIO ─────────────────────────────────────────────────────────
#
# The Tauri app and WebKitWebDriver are both spawned by wdio.conf.ts's
# onPrepare/onComplete hooks. Export environment variables so wdio.conf.ts
# picks them up.

export PIDROID_MOCK_LLM=1
export PIDROID_TEST_SEAM=1
export WEBKIT_WEBDRIVER_BIN
export WEBKIT_INSPECTOR_PORT="${WEBKIT_INSPECTOR_PORT:-9222}"
export WEBKITWEBDRIVER_PORT="${WEBKITWEBDRIVER_PORT:-4445}"

echo "[run-webdriver] running wdio (app + WebKitWebDriver spawned by wdio.conf.ts)..."
exec npx wdio run wdio.conf.ts "$@"
