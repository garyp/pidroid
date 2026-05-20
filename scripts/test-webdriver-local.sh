#!/usr/bin/env bash
# test-webdriver-local.sh — local WebDriver test loop via podman (or docker).
#
# Usage:
#   npm run test:webdriver:local          # run the full suite
#   npm run test:webdriver:local -- --spec tests/webdriver/happy-path.spec.ts
#
# First run: ~10 min (image build: Ubuntu packages + Node 24 + Rust + tauri-driver,
#            then cargo build of the Tauri binary).
# Subsequent runs: ~2 min (image cached; only incremental cargo build + test run).
#
# Named volumes preserve expensive build artifacts across runs:
#   pidroid-webdriver-cargo-vol  — cargo registry cache (crates.io downloads)
#   pidroid-webdriver-npm        — npm package cache

set -euo pipefail

# ── Pick container runtime ────────────────────────────────────────────────────
if command -v podman >/dev/null 2>&1; then
  CONTAINER_RUNTIME="podman"
elif command -v docker >/dev/null 2>&1; then
  CONTAINER_RUNTIME="docker"
else
  echo "ERROR: neither podman nor docker found in PATH." >&2
  echo "  Install podman (preferred on openSUSE): sudo zypper install podman" >&2
  echo "  Or docker: https://docs.docker.com/get-docker/" >&2
  exit 1
fi
echo "[test:webdriver:local] using container runtime: $CONTAINER_RUNTIME"

# ── Resolve repo root ─────────────────────────────────────────────────────────
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# ── Build (or reuse cached) image ─────────────────────────────────────────────
IMAGE_TAG="pidroid-webdriver:latest"
CONTAINERFILE="$REPO_ROOT/docker/webdriver.Containerfile"

echo "[test:webdriver:local] building image $IMAGE_TAG (skipped if layers are cached)..."
"$CONTAINER_RUNTIME" build \
  --tag "$IMAGE_TAG" \
  --file "$CONTAINERFILE" \
  "$REPO_ROOT/docker"

# ── Run the test suite in the container ───────────────────────────────────────
# Bind-mount the repo at /work (with :Z for SELinux relabelling — safe on
# non-SELinux hosts too).
# Named volumes cache cargo registry and npm packages between runs.
echo "[test:webdriver:local] launching container..."
"$CONTAINER_RUNTIME" run \
  --rm \
  --interactive \
  --tty \
  --volume "$REPO_ROOT:/work:Z" \
  --volume "pidroid-webdriver-cargo-vol:/cargo-cache-vol" \
  --volume "pidroid-webdriver-npm:/npm-cache" \
  --workdir /work \
  "$IMAGE_TAG" \
  bash scripts/run-webdriver-in-container.sh "$@"
