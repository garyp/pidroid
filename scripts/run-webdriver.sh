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

# ── Run WebDriverIO ─────────────────────────────────────────────────────────
#
# tauri-driver is spawned by wdio.conf.ts's onPrepare/onComplete hooks so it
# stays inside wdio's own lifecycle. Spawning it from the shell wrapper too
# would double-launch (the second instance fails to bind the same port and
# leaves the first one serving stale state).
#
# TAURI_DRIVER_BIN/PORT are exported so wdio.conf.ts picks them up.
export TAURI_DRIVER_BIN
export TAURI_DRIVER_PORT
export TAURI_DRIVER_NATIVE_PORT
export PIDROID_MOCK_LLM=1
export PIDROID_TEST_SEAM=1

echo "[run-webdriver] running wdio (tauri-driver spawned by wdio.conf.ts)..."
exec npx wdio run wdio.conf.ts "$@"
