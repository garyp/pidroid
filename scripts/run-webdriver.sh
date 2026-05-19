#!/usr/bin/env bash
# run-webdriver.sh — orchestrate tauri-driver + WebDriverIO
#
# Starts tauri-driver in the background, runs `npx wdio`, and tears down on
# exit (clean or signal). Exits with wdio's exit code so CI picks it up.
#
# Usage:
#   ./scripts/run-webdriver.sh [wdio-args...]
#
# Environment variables:
#   TAURI_DRIVER_BIN  Path to tauri-driver binary
#                     (default: ~/.cargo/bin/tauri-driver)
#   TAURI_DRIVER_PORT tauri-driver intermediary port (default: 4444)
#   PIDROID_APP_BINARY Path to the compiled Tauri binary (optional)
#
# Prerequisites:
#   - tauri-driver installed (cargo install tauri-driver)
#   - WebKitWebDriver installed (Linux only, webkit2gtk-driver package)
#   - Tauri desktop binary built (cargo build --manifest-path src-tauri/Cargo.toml)

set -euo pipefail

TAURI_DRIVER_BIN="${TAURI_DRIVER_BIN:-$HOME/.cargo/bin/tauri-driver}"
TAURI_DRIVER_PORT="${TAURI_DRIVER_PORT:-4444}"
TAURI_DRIVER_NATIVE_PORT="${TAURI_DRIVER_NATIVE_PORT:-4445}"

# ── Validate prerequisites ──────────────────────────────────────────────────

if [[ ! -x "$TAURI_DRIVER_BIN" ]]; then
  echo "ERROR: tauri-driver not found at $TAURI_DRIVER_BIN" >&2
  echo "Install with: cargo install tauri-driver" >&2
  echo "Or set TAURI_DRIVER_BIN=/path/to/tauri-driver" >&2
  exit 1
fi

# ── Start tauri-driver ──────────────────────────────────────────────────────

TAURI_DRIVER_PID=""

cleanup() {
  if [[ -n "$TAURI_DRIVER_PID" ]]; then
    echo "[run-webdriver] stopping tauri-driver (pid $TAURI_DRIVER_PID)"
    kill "$TAURI_DRIVER_PID" 2>/dev/null || true
    wait "$TAURI_DRIVER_PID" 2>/dev/null || true
    TAURI_DRIVER_PID=""
  fi
}

trap cleanup EXIT INT TERM

echo "[run-webdriver] starting tauri-driver on port $TAURI_DRIVER_PORT..."
PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 \
  "$TAURI_DRIVER_BIN" \
  --port "$TAURI_DRIVER_PORT" \
  --native-port "$TAURI_DRIVER_NATIVE_PORT" \
  &
TAURI_DRIVER_PID=$!

# Give tauri-driver a moment to bind its port before wdio tries to connect.
# 2s is generous; the server is local and starts near-instantly.
sleep 2

# Verify tauri-driver started (the process should still be alive).
if ! kill -0 "$TAURI_DRIVER_PID" 2>/dev/null; then
  echo "ERROR: tauri-driver exited prematurely" >&2
  exit 1
fi

# ── Run WebDriverIO ─────────────────────────────────────────────────────────

echo "[run-webdriver] running wdio..."
# wdio.conf.ts also manages tauri-driver lifecycle (onPrepare/onComplete), but
# the shell wrapper provides belt-and-suspenders cleanup via the trap above.
set +e
npx wdio run wdio.conf.ts "$@"
WDIO_EXIT=$?
set -e

# cleanup() will kill tauri-driver via trap EXIT.
exit $WDIO_EXIT
