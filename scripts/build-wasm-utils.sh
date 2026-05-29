#!/usr/bin/env bash
# Build findutils.wasm and diffutils.wasm from source (uutils forks).
#
# WHY THIS EXISTS
#   Neither uutils/findutils nor uutils/diffutils ship WASI release artifacts.
#   We build them locally and copy the .wasm outputs into
#   src-tauri/resources/wasm/, where build.rs will pick them up at compile time.
#
# PREREQUISITES
#   - Rust toolchain with the wasm32-wasip1 target:
#       rustup target add wasm32-wasip1
#   - (Optional) binaryen's wasm-opt for post-build size reduction.
#
# USAGE
#   npm run wasm:build-utils
#   # or directly:
#   bash scripts/build-wasm-utils.sh
#
# NOTE: This step is NOT part of the normal `npm run build` pipeline because
# it takes several minutes and requires the Rust toolchain. Run it once when
# you want to update the local binaries, then commit the lockfile update if
# you pin hashes.
#
# PINNED VERSIONS
#   findutils: uutils/findutils tag v0.8.0
#   diffutils: uutils/diffutils tag v0.5.0

set -euo pipefail

# ---------------------------------------------------------------------------
# Fail-fast helpers
# ---------------------------------------------------------------------------

die() {
  echo "[wasm-build] ERROR: $*" >&2
  exit 1
}

info() {
  echo "[wasm-build] $*"
}

# stamp_ok <wasm_dest> <expected_version>
# Returns 0 (true) if wasm_dest exists and its .stamp file matches expected_version.
stamp_ok() {
  local wasm="$1" expected="$2"
  [[ -f "$wasm" ]] && [[ -f "${wasm}.stamp" ]] && [[ "$(cat "${wasm}.stamp")" == "$expected" ]]
}

# ---------------------------------------------------------------------------
# Prerequisite checks
# ---------------------------------------------------------------------------

if ! command -v cargo &>/dev/null; then
  die "cargo not found. Install Rust via rustup: https://rustup.rs/"
fi

if ! command -v rustup &>/dev/null; then
  die "rustup not found. Install it at https://rustup.rs/ then run: rustup target add wasm32-wasip1"
fi

if ! rustup target list --installed | grep -q '^wasm32-wasip1$'; then
  die "wasm32-wasip1 target not installed. Run: rustup target add wasm32-wasip1"
fi

HAVE_WASM_OPT=false
if command -v wasm-opt &>/dev/null; then
  HAVE_WASM_OPT=true
  info "wasm-opt found — will apply -Oz after build"
else
  info "wasm-opt not found — skipping optimisation (install binaryen to enable)"
fi

# ---------------------------------------------------------------------------
# Paths
# ---------------------------------------------------------------------------

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
DEST_DIR="$REPO_ROOT/src-tauri/resources/wasm"
CACHE_DIR="${HOME}/.cache/pidroid-wasm-build"

mkdir -p "$DEST_DIR" "$CACHE_DIR"

# ---------------------------------------------------------------------------
# Build helper
# ---------------------------------------------------------------------------

# build_wasm <repo_url> <tag> <cache_subdir> <crate_name> <dest_wasm>
build_wasm() {
  local repo_url="$1"
  local tag="$2"
  local cache_subdir="$3"
  local crate_name="$4"
  local dest_wasm="$5"

  local clone_dir="$CACHE_DIR/$cache_subdir"

  if [[ -d "$clone_dir/.git" ]]; then
    info "$crate_name: cached clone found at $clone_dir, fetching latest tags…"
    git -C "$clone_dir" fetch --tags --quiet
  else
    info "$crate_name: cloning $repo_url into $clone_dir…"
    git clone --quiet "$repo_url" "$clone_dir"
  fi

  info "$crate_name: checking out $tag…"
  git -C "$clone_dir" checkout --quiet "$tag"

  info "$crate_name: building (cargo build --release --locked --target wasm32-wasip1)…"
  cargo build \
    --manifest-path "$clone_dir/Cargo.toml" \
    --release \
    --locked \
    --target wasm32-wasip1 \
    --package "$crate_name" \
    2>&1 | sed "s/^/  /"

  # Cargo places the output at target/wasm32-wasip1/release/<name>.wasm
  local built="$clone_dir/target/wasm32-wasip1/release/${crate_name}.wasm"
  if [[ ! -f "$built" ]]; then
    # Some crates produce a hyphenated name
    local hyphen_name="${crate_name//_/-}"
    built="$clone_dir/target/wasm32-wasip1/release/${hyphen_name}.wasm"
    if [[ ! -f "$built" ]]; then
      die "$crate_name: expected output not found at $built (or hyphenated variant). Check cargo output above."
    fi
  fi

  if $HAVE_WASM_OPT; then
    info "$crate_name: running wasm-opt -Oz…"
    wasm-opt -Oz -o "$built" "$built"
  fi

  cp "$built" "$dest_wasm"
  local size
  size=$(wc -c < "$dest_wasm")
  info "$crate_name: written to $dest_wasm (${size} bytes)"
}

# ---------------------------------------------------------------------------
# findutils
# ---------------------------------------------------------------------------

info "=== Building findutils ==="
if stamp_ok "$DEST_DIR/findutils.wasm" "v0.8.0"; then
  info "findutils: up-to-date (v0.8.0), skipping"
else
  build_wasm \
    "https://github.com/uutils/findutils.git" \
    "v0.8.0" \
    "findutils" \
    "findutils" \
    "$DEST_DIR/findutils.wasm"
  printf 'v0.8.0' > "$DEST_DIR/findutils.wasm.stamp" || die "failed to write findutils.wasm.stamp"
fi

# ---------------------------------------------------------------------------
# diffutils
# ---------------------------------------------------------------------------

info "=== Building diffutils ==="
if stamp_ok "$DEST_DIR/diffutils.wasm" "v0.5.0"; then
  info "diffutils: up-to-date (v0.5.0), skipping"
else
  build_wasm \
    "https://github.com/uutils/diffutils.git" \
    "v0.5.0" \
    "diffutils" \
    "diffutils" \
    "$DEST_DIR/diffutils.wasm"
  printf 'v0.5.0' > "$DEST_DIR/diffutils.wasm.stamp" || die "failed to write diffutils.wasm.stamp"
fi

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------

info "Done. Files written:"
for f in findutils.wasm diffutils.wasm; do
  if [[ -f "$DEST_DIR/$f" ]]; then
    size=$(wc -c < "$DEST_DIR/$f")
    info "  $DEST_DIR/$f  (${size} bytes)"
  fi
done

info ""
info "Next steps:"
info "  1. Run 'cargo check --manifest-path src-tauri/Cargo.toml' to verify build.rs picks them up."
info "  2. Add sha256 entries to bundle.lock.json if you want to distribute pre-built binaries."
