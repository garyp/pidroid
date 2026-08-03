#!/usr/bin/env bash
# fetch-npu-runtime.sh
#
# Fetches the Google Tensor NPU dispatch library into the local-llm plugin's
# jniLibs so the built APK can run AOT-compiled `.litertlm` artifacts on the
# Pixel Tensor NPU. Without it, loading `gemma-4-E2B-it_Google_Tensor_G5.litertlm`
# with Backend.NPU crashes inside Engine.initialize() with LiteRT's
# "No dispatch library found in <dir>" — LiteRT resolves the vendor dispatch
# library by walking the directory it is pointed at (nativeLibraryDir), and the
# litertlm-android AAR ships no such library.
#
# Design + root cause:
#   docs/superpowers/specs/2026-08-03-tensor-npu-runtime-bundling-design.md
#
# Scope: exactly one file, libLiteRtDispatch_GoogleTensor.so (arm64-v8a). Not the
# JIT compiler plugin (our catalog is AOT), not the Tensor driver (a system
# library on Pixel), not Qualcomm/MediaTek/Samsung (no catalog variant, or a
# whole vendor SDK — see the design's "Scope" section).
#
# Wired into the pre-android:* npm hooks and android:init, so a fresh checkout
# cannot silently build an NPU-less APK. Set PIDROID_SKIP_NPU_RUNTIME=1 to skip
# it — for environments with no route to GitHub release assets (including the
# Claude Code remote sandbox, whose GitHub gateway is scoped to this repo) and
# for CI jobs that only `cargo check`.
#
# The extracted .so is gitignored: it is a Google-built binary, so the repo stays
# binary-free and version bumps are one-line edits to the pins below.

set -euo pipefail

# --- Pins -------------------------------------------------------------------
# Mirrored in scripts/android-versions.env; tests/android-versions-consistency.test.ts
# fails if they drift. Kept as literals here (not sourced from the env file) so
# this script stays self-contained and can travel with the plugin if it is ever
# extracted to its own repository. An env var of the same name still overrides,
# for CI/manual pinning.
LITERT_NPU_RUNTIME_VERSION="${LITERT_NPU_RUNTIME_VERSION:-2.1.6}"
# Trust-on-first-download baseline. Empty => compute, print, and continue.
# Non-empty => a mismatch is a hard error. Mirrors the test-model provisioning
# TOFU in tests/android/global-setup.ts.
LITERT_NPU_RUNTIME_SHA256="${LITERT_NPU_RUNTIME_SHA256:-}"

# --- Paths ------------------------------------------------------------------
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

# The member we extract from the zip. Inferred from the sibling MediaTek module's
# path in google-ai-edge/litert-samples' Bazel BUILD; UNVERIFIED against the real
# Google Tensor zip (this repo's GitHub gateway 403s release assets). Step "extract"
# below fails loudly with the zip's real listing if this member is absent, so a
# layout mismatch aborts rather than producing an APK with no dispatch library.
ZIP_MEMBER="litert_npu_runtime_libraries/google_tensor_runtime/src/main/jni/arm64-v8a/libLiteRtDispatch_GoogleTensor.so"
DISPATCH_LIB_NAME="libLiteRtDispatch_GoogleTensor.so"
DEST_DIR="$REPO_ROOT/src-tauri/plugins/tauri-plugin-local-llm/android/src/main/jniLibs/arm64-v8a"
DEST_FILE="$DEST_DIR/$DISPATCH_LIB_NAME"

CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/pidroid-npu-runtime"
ZIP_NAME="litert_npu_runtime_libraries.zip"
CACHED_ZIP="$CACHE_DIR/litert_npu_runtime_libraries-${LITERT_NPU_RUNTIME_VERSION}.zip"
DOWNLOAD_URL="https://github.com/google-ai-edge/LiteRT/releases/download/v${LITERT_NPU_RUNTIME_VERSION}/${ZIP_NAME}"

log()  { printf '[fetch-npu-runtime] %s\n' "$*"; }
warn() { printf '[fetch-npu-runtime] WARNING: %s\n' "$*" >&2; }
die()  { printf '[fetch-npu-runtime] ERROR: %s\n' "$*" >&2; exit 1; }

if [[ "${PIDROID_SKIP_NPU_RUNTIME:-}" == "1" ]]; then
  log "PIDROID_SKIP_NPU_RUNTIME=1 — skipping NPU runtime fetch."
  log "The APK will build WITHOUT the Tensor NPU dispatch library; loadModel({backend:\"npu\"}) will report it is not bundled."
  exit 0
fi

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    die "neither sha256sum nor shasum is available to verify the download"
  fi
}

# --- Idempotence: already-present matching file is a no-op -------------------
# "Matching" means: a non-empty pin that the on-disk file already satisfies.
# With an empty (TOFU) pin we cannot assert a match, so fall through to the
# normal path, which is itself a no-op once the cache is warm.
if [[ -f "$DEST_FILE" && -n "$LITERT_NPU_RUNTIME_SHA256" ]]; then
  # The pin is on the ZIP, not the extracted member, so we cannot compare the
  # dest file's hash to it directly. A warm cache whose zip matches the pin is
  # the authoritative "already done" signal.
  if [[ -f "$CACHED_ZIP" ]] && [[ "$(sha256_of "$CACHED_ZIP")" == "$LITERT_NPU_RUNTIME_SHA256" ]]; then
    log "$DISPATCH_LIB_NAME already present and cache matches the pin — nothing to do."
    exit 0
  fi
fi

# --- Download (cached) -------------------------------------------------------
mkdir -p "$CACHE_DIR"
if [[ -f "$CACHED_ZIP" ]]; then
  log "Using cached $ZIP_NAME ($CACHED_ZIP)."
else
  command -v curl >/dev/null 2>&1 || die "curl is required to download the NPU runtime"
  log "Downloading $DOWNLOAD_URL"
  # Download to a temp file first so an interrupted transfer never leaves a
  # truncated file in the cache that a later run would trust.
  tmp_zip="$(mktemp "$CACHE_DIR/download.XXXXXX")"
  trap 'rm -f "$tmp_zip"' EXIT
  if ! curl -fL --retry 3 -o "$tmp_zip" "$DOWNLOAD_URL"; then
    die "download failed for $DOWNLOAD_URL — set PIDROID_SKIP_NPU_RUNTIME=1 to build without the NPU runtime (no route to GitHub release assets?)"
  fi
  mv "$tmp_zip" "$CACHED_ZIP"
  trap - EXIT
fi

# --- Verify sha256 (TOFU) ----------------------------------------------------
actual_sha="$(sha256_of "$CACHED_ZIP")"
if [[ -z "$LITERT_NPU_RUNTIME_SHA256" ]]; then
  log "================================================================"
  log "TRUST-ON-FIRST-DOWNLOAD: no LITERT_NPU_RUNTIME_SHA256 pinned yet."
  log "Computed sha256 of $ZIP_NAME (v$LITERT_NPU_RUNTIME_VERSION):"
  log "    $actual_sha"
  log "Pin this in scripts/android-versions.env AND fetch-npu-runtime.sh to lock it."
  log "================================================================"
elif [[ "$actual_sha" != "$LITERT_NPU_RUNTIME_SHA256" ]]; then
  die "sha256 mismatch for $CACHED_ZIP: expected $LITERT_NPU_RUNTIME_SHA256, got $actual_sha. Delete the cached file and retry, or update the pin if the release legitimately changed."
fi

# --- Extract the single member ----------------------------------------------
command -v unzip >/dev/null 2>&1 || die "unzip is required to extract the NPU runtime"
if ! unzip -l "$CACHED_ZIP" "$ZIP_MEMBER" >/dev/null 2>&1; then
  # This is precisely the failure mode the whole design exists to remove: a
  # layout guess that no longer matches must abort loudly, not silently produce
  # an APK with no dispatch library.
  {
    echo "expected member not found in the zip:"
    echo "    $ZIP_MEMBER"
    echo "actual zip listing:"
    unzip -l "$CACHED_ZIP" || true
  } >&2
  die "the Google Tensor dispatch library was not at the inferred path (see listing above); the zip layout has changed — update ZIP_MEMBER in this script"
fi

mkdir -p "$DEST_DIR"
# -j strips the archive path; -o overwrites; extract straight into DEST_DIR.
unzip -o -j "$CACHED_ZIP" "$ZIP_MEMBER" -d "$DEST_DIR" >/dev/null
[[ -f "$DEST_FILE" ]] || die "extraction reported success but $DEST_FILE is missing"
log "Extracted $DISPATCH_LIB_NAME -> ${DEST_FILE#"$REPO_ROOT/"}"

# --- Advisory: 16 KB ELF alignment ------------------------------------------
# Pixel 10 runs 16 KB memory pages; a 4 KB-aligned shared library cannot be
# loaded there at all. Advisory only — skipped when no readelf is on PATH.
readelf_bin=""
if command -v llvm-readelf >/dev/null 2>&1; then
  readelf_bin="llvm-readelf"
elif command -v readelf >/dev/null 2>&1; then
  readelf_bin="readelf"
fi
if [[ -n "$readelf_bin" ]]; then
  # The alignment is the last field on each LOAD program-header line. 16 KB is
  # 0x4000; anything smaller (typically 0x1000 = 4 KB) will not load on Pixel 10.
  min_align="$("$readelf_bin" -l "$DEST_FILE" 2>/dev/null \
    | awk '/LOAD/ { a = strtonum($NF); if (min == 0 || a < min) min = a } END { print min+0 }')"
  if [[ "${min_align:-0}" -gt 0 && "$min_align" -lt 16384 ]]; then
    warn "$DISPATCH_LIB_NAME LOAD segments are ${min_align}-byte aligned (< 16384). Pixel 10 uses 16 KB pages and will fail to load a 4 KB-aligned library."
  else
    log "ELF LOAD alignment OK (>= 16 KB)."
  fi
else
  log "No readelf on PATH — skipping 16 KB alignment check (advisory)."
fi

log "Done."
