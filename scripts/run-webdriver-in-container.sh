#!/usr/bin/env bash
# run-webdriver-in-container.sh — runs inside the podman/docker container.
#
# Called by scripts/test-webdriver-local.sh via `podman run ... bash scripts/run-webdriver-in-container.sh`.
# The repo is bind-mounted at /work and this script runs from there.
#
# Steps:
#   1. npm install (uses the /npm-cache volume, fast after first run)
#   2. Fetch WASM bundle (idempotent; skips if already cached in OPFS/container)
#   3. npm run build — build the Vite frontend to dist/
#   4. cargo build with tauri/custom-protocol — embed the frontend
#   5. bash scripts/run-webdriver.sh

set -euo pipefail

# The cargo toolchain is baked into the image at /cargo.
# At runtime the pidroid-webdriver-cargo-vol named volume is mounted at
# /cargo-cache-vol. Point CARGO_HOME there so the crates.io registry cache
# accumulates in the volume and is reused across container runs.
# The cargo binary at /cargo/bin/cargo respects the runtime CARGO_HOME.
export CARGO_HOME=/cargo-cache-vol

# Verify WebKitWebDriver is available (required by the test suite).
if ! command -v WebKitWebDriver >/dev/null 2>&1; then
  echo "[container] ERROR: WebKitWebDriver not found in PATH." >&2
  echo "  The image should have webkit2gtk-driver installed." >&2
  exit 1
fi

# ── npm install ───────────────────────────────────────────────────────────────
echo "[container] running npm install..."
npm install --no-fund --no-audit

# ── Fetch WASM bundle ─────────────────────────────────────────────────────────
echo "[container] fetching WASM bundle (idempotent)..."
npm run wasm:fetch

# ── Build frontend ────────────────────────────────────────────────────────────
# The Tauri binary must embed the frontend assets (no Vite dev server in the
# container). Build the Vite bundle into dist/ first.
echo "[container] building Vite frontend (dist/)..."
npm run build

# ── Build Tauri desktop binary ────────────────────────────────────────────────
# Debug binary with the tauri/custom-protocol feature so the frontend is
# embedded via Tauri's asset server (tauri:// protocol) rather than fetched
# from http://localhost:1420. Without this feature the WebView tries to connect
# to the Vite dev server, which is not running in the container, and
# WebKitWebDriver's session creation fails because the page never loads.
#
# src-tauri/target lives inside the bind-mounted /work so the build is
# incremental between container runs.
echo "[container] building Tauri desktop binary (debug, custom-protocol)..."
cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol

# ── Run WebDriver suite ───────────────────────────────────────────────────────
echo "[container] running WebDriver test suite..."
exec bash scripts/run-webdriver.sh "$@"
