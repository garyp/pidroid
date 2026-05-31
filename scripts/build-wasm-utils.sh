#!/usr/bin/env bash
# Build diffutils.wasm from source (uutils fork).
#
# WHY THIS EXISTS
#   uutils/diffutils does not ship WASI release artifacts.
#   We build it locally and copy the .wasm output into
#   src-tauri/resources/wasm/, where build.rs picks it up at compile time.
#
# DEFERRED TOOLS
#   findutils.wasm: uutils/findutils has deep Unix syscall dependencies
#     (getgrnam, getpwnam, sysconf(ARG_MAX)) with no WASI equivalents.
#     No current release or main-branch commit compiles for wasm32-wasip1.
#     Deferred until upstream adds WASI support. Tracking: the diffutils
#     WASM fix landed at https://github.com/uutils/diffutils/pull/215; a
#     similar effort would be needed for findutils.
#   ripgrep.wasm: no official WASI build available upstream.
#
# PREREQUISITES
#   - Rust toolchain with the wasm32-wasip1 target:
#       rustup target add wasm32-wasip1
#   - (Optional) binaryen's wasm-opt for post-build size reduction.
#   - (Optional) wasi-libc for tools with C dependencies. Not required for
#     diffutils (pure Rust), but install if adding future C-dependent tools:
#       sudo zypper install wasi-libc   # openSUSE
#       sudo apt-get install wasi-libc  # Ubuntu/Debian
#
# USAGE
#   npm run wasm:build-utils
#   # or directly:
#   bash scripts/build-wasm-utils.sh
#
# PINNED VERSIONS
#   diffutils: uutils/diffutils commit 250f935 (post-WASM-fix, main branch)
#     The v0.5.0 release tag predates the wasm32-wasip1 fix (PR #215).
#     Pin to this specific commit until a release tag that includes the fix.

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

# Locate the WASI sysroot for tools with C dependencies (e.g. onig_sys).
# diffutils is pure Rust and does not require this; it is set up as a
# convenience for any future tools that add C-FFI crates.
if [[ -z "${WASI_SYSROOT:-}" ]]; then
  for candidate in \
      /usr/share/wasi-sysroot \
      /opt/wasi-sdk/share/wasi-sysroot \
      "${HOME}/.local/share/wasi-sysroot"; do
    if [[ -d "$candidate/include" ]]; then
      export WASI_SYSROOT="$candidate"
      info "WASI_SYSROOT auto-detected at $WASI_SYSROOT"
      break
    fi
  done
fi

if [[ -n "${WASI_SYSROOT:-}" ]]; then
  # Point the cc crate's clang driver at the WASI sysroot so it can find stdlib.h etc.
  export CC_wasm32_wasip1="${CC_wasm32_wasip1:-clang --sysroot=${WASI_SYSROOT}}"
else
  info "WASI_SYSROOT not found — C-based WASM crates will not compile (not needed for diffutils)"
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

# build_wasm <repo_url> <ref> <cache_subdir> <crate_name> <dest_wasm>
# <ref> may be a tag, branch name, or commit hash.
build_wasm() {
  local repo_url="$1"
  local ref="$2"
  local cache_subdir="$3"
  local crate_name="$4"
  local dest_wasm="$5"

  local clone_dir="$CACHE_DIR/$cache_subdir"

  if [[ -d "$clone_dir/.git" ]]; then
    info "$crate_name: cached clone found at $clone_dir, fetching…"
    git -C "$clone_dir" fetch origin --quiet
  else
    info "$crate_name: cloning $repo_url into $clone_dir…"
    git clone --quiet "$repo_url" "$clone_dir"
  fi

  info "$crate_name: checking out $ref…"
  git -C "$clone_dir" checkout --quiet "$ref"

  # Update deps that were WASI-incompatible in older lockfile versions.
  # same-file ≥1.0.6 and iana-time-zone ≥0.1.65 added wasm32-wasip1 support.
  # This is a no-op when the pinned ref already has compatible versions.
  info "$crate_name: refreshing WASI-compatible dep versions (same-file, iana-time-zone)…"
  cargo update \
    --manifest-path "$clone_dir/Cargo.toml" \
    -p same-file \
    -p iana-time-zone \
    2>&1 | sed "s/^/  /"

  info "$crate_name: building (cargo build --release --target wasm32-wasip1)…"
  cargo build \
    --manifest-path "$clone_dir/Cargo.toml" \
    --release \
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
# diffutils
# ---------------------------------------------------------------------------
# Pin: uutils/diffutils commit 250f935 (main branch, post PR #215 WASM fix).
# The v0.5.0 release tag predates the fix; bump this hash when a new release
# tag that includes the fix is cut.

DIFFUTILS_REF="250f935efea486de8d0452c9d3d105d683a0f34b"

info "=== Building diffutils ==="
if stamp_ok "$DEST_DIR/diffutils.wasm" "$DIFFUTILS_REF"; then
  info "diffutils: up-to-date ($DIFFUTILS_REF), skipping"
else
  build_wasm \
    "https://github.com/uutils/diffutils.git" \
    "$DIFFUTILS_REF" \
    "diffutils" \
    "diffutils" \
    "$DEST_DIR/diffutils.wasm"
  printf '%s' "$DIFFUTILS_REF" > "$DEST_DIR/diffutils.wasm.stamp" || die "failed to write diffutils.wasm.stamp"
fi

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------

info "Done. Files written:"
for f in diffutils.wasm; do
  if [[ -f "$DEST_DIR/$f" ]]; then
    size=$(wc -c < "$DEST_DIR/$f")
    info "  $DEST_DIR/$f  (${size} bytes)"
  fi
done

info ""
info "Deferred (not built — no WASI-compatible upstream version):"
info "  findutils.wasm — deep Unix syscall deps; track uutils/findutils for a future WASM port"
info "  ripgrep.wasm   — no upstream WASI build available"
info ""
info "Next steps:"
info "  1. Run 'cargo check --manifest-path src-tauri/Cargo.toml' to verify build.rs picks up diffutils.wasm."
