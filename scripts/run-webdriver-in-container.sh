#!/usr/bin/env bash
# run-webdriver-in-container.sh — runs inside the podman/docker container.
#
# Called by scripts/test-webdriver-local.sh via `podman run ... bash scripts/run-webdriver-in-container.sh`.
# The repo is bind-mounted at /work and this script runs from there.
#
# Steps:
#   1. npm install (uses the /npm-cache volume, fast after first run)
#   2. Fetch WASM bundle (idempotent; skips if already cached in OPFS/container)
#   3. cargo build -- Tauri desktop binary (incremental; fast after first run)
#   4. bash scripts/run-webdriver.sh

set -euo pipefail

# The cargo toolchain is baked into the image at /cargo.
# At runtime the pidroid-webdriver-cargo-vol named volume is mounted at
# /cargo-cache-vol. Point CARGO_HOME there so the crates.io registry cache
# accumulates in the volume and is reused across container runs.
# The cargo binary at /cargo/bin/cargo respects the runtime CARGO_HOME.
export CARGO_HOME=/cargo-cache-vol

# tauri-driver is installed into /cargo/bin at image build time.
# Verify it is reachable before spending time on the cargo build.
TAURI_DRIVER_BIN="${TAURI_DRIVER_BIN:-/cargo/bin/tauri-driver}"
if [[ ! -x "$TAURI_DRIVER_BIN" ]]; then
  echo "[container] ERROR: tauri-driver not found at $TAURI_DRIVER_BIN" >&2
  echo "  The container image may be stale. Rebuild with:" >&2
  echo "    podman build -t pidroid-webdriver:latest -f docker/webdriver.Containerfile docker/" >&2
  exit 1
fi
export TAURI_DRIVER_BIN

# ── npm install ───────────────────────────────────────────────────────────────
echo "[container] running npm install..."
npm install --no-fund --no-audit

# ── Fetch WASM bundle ─────────────────────────────────────────────────────────
echo "[container] fetching WASM bundle (idempotent)..."
npm run wasm:fetch

# ── Build Tauri desktop binary ────────────────────────────────────────────────
# Matches what CI does: debug binary only, no bundle (no .deb/.AppImage needed).
# The src-tauri/target directory lives inside the bind-mounted /work so the
# build is incremental between container runs.
echo "[container] building Tauri desktop binary (debug)..."
cargo build --manifest-path src-tauri/Cargo.toml

# ── Run WebDriver suite ───────────────────────────────────────────────────────
echo "[container] running WebDriver test suite..."
exec bash scripts/run-webdriver.sh "$@"
