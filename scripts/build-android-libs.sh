#!/usr/bin/env bash
# Builds libpidroid_core.so, libpidroid_convert.so (the isolated converter, Tasks 8b, 11b),
# libpidroid_codemode.so (codemode's isolated VM processes, plan 2c Task 1b) and
# libpidroid_runtime.so (the JS runtime's isolated processes, Phase 4 Task 7) for the Android app
# (called by the Gradle tasks buildRustDebug, buildRustDev and buildRustRelease; see ui/android/README.md).
#
#   scripts/build-android-libs.sh <outDir> <abis> [test-hooks] [trusted-process]
#
# <outDir> receives <abi>/libpidroid_core.so, <abi>/libpidroid_convert.so,
# <abi>/libpidroid_codemode.so and <abi>/libpidroid_runtime.so, and nothing else (a dependency's cdylib such as
# liboxc_sourcemap-*.so, which cargo-ndk copies too, is removed); <abis> is comma-separated (arm64-v8a,x86_64).
# With `test-hooks` the library is built with that feature (the debug APK); without it, with
# no features (the device build). With `trusted-process` (the debug and dev APKs) the core starts the idle trusted
# process and the runtime library's trusted bundle carries its filler. All are --release builds. The host tools that run here first (the bundler and the
# prefill) are debug builds: they write the same bytes and compile several times faster.
set -euo pipefail

usage() {
  echo "usage: $0 <outDir> <abis> [test-hooks] [trusted-process]" >&2
  exit 2
}
[ $# -ge 2 ] || usage
OUT="$1"
ABIS="$2"
shift 2
FEATURES=()
RUNTIME_FEATURES=jni
for flag in "$@"; do
  case "$flag" in
    test-hooks) FEATURES+=(--features test-hooks) ;;
    trusted-process)
      FEATURES+=(--features trusted-process)
      RUNTIME_FEATURES=jni,trusted-filler
      ;;
    *) usage ;;
  esac
done
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$ROOT/scripts/android-env.sh"
# For the debug host tools, as scripts/test.sh sets them: no debug info or incremental caches.
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export CARGO_PROFILE_DEV_STRIP="${CARGO_PROFILE_DEV_STRIP:-symbols}"
: "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME, or ANDROID_HOME with the NDK installed under it (r30, 30.0.16248370)}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

# PiDroid's JavaScript ships as source, not as a bundle: `npm run build` writes runtime-js/dist/base (src, build-config.json
# and the npm files the build reads), which libpidroid_core.so embeds as base.tar.gz. The phone builds it (Rolldown in the
# converter, QuickJS in the runtime child) and caches the bytecode. No bytecode is embedded in any library; the one
# prefilled cache entry below goes inside that archive (`base-cache/`), so a fresh install's first boot is a cache hit.
cd "$ROOT/runtime-js"
# scripts/test.sh exports PIDROID_JS_BUILT=1 after its own build, so each Gradle Rust task does not repeat it.
# (A repeat is harmless anyway: build.mjs rewrites a file only when its content changed.)
if [ -z "${PIDROID_JS_BUILT:-}" ]; then
  if [ ! -d node_modules ]; then
    npm ci
  fi
  npm run build
  npm run build:conformance
fi

# The prefilled cache: the same loading path as the phone's, run here on the host (Rolldown and QuickJS in
# this process), written to runtime-js/dist/base-cache, which pidroid-core's build.rs packs into base.tar.gz. Before any
# Android cargo step, so the core's build embeds it; the host binary is never packaged. The output is left untouched when
# nothing changed, so a rebuild with no JS change does not rebuild the core.
cd "$ROOT/core"
cargo run -p pidroid-core --bin pidroid-prefill --features convert-child,in-process-runtime -- \
  "$ROOT/runtime-js/dist/base" "$ROOT/runtime-js/dist"
[ -f "$ROOT/runtime-js/dist/base-cache/version" ] || { echo "build-android-libs: the prefill wrote no base-cache" >&2; exit 1; }

# Bindgen (rquickjs on Android) needs the NDK's libclang and an API-versioned target: NDK r30's
# sys/cdefs.h refuses unversioned triples, and cargo-ndk 4.1.2 passes unversioned ones. The
# dashed variables take precedence over cargo-ndk's, so they repeat its --sysroot and -I.
HOST_TAG="$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)"
LLVM="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG"
if [ ! -d "$LLVM" ]; then
  # Most NDKs ship x86_64 host tools only (emulated on arm64 hosts).
  LLVM="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64"
fi
SYSROOT="$LLVM/sysroot"
export LIBCLANG_PATH="${LIBCLANG_PATH:-$LLVM/lib}"

TARGETS=()
IFS=, read -r -a ABI_LIST <<<"$ABIS"
for abi in "${ABI_LIST[@]}"; do
  TARGETS+=(-t "$abi")
done

# From core/, so core/.cargo/config.toml applies (SQLite without load_extension); cargo-ndk
# 4.1.2 ignores --manifest-path.
cd "$ROOT/core"
# The variable names contain dashes, so they are set with env rather than export.
env "BINDGEN_EXTRA_CLANG_ARGS_aarch64-linux-android=--target=aarch64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/aarch64-linux-android" \
  "BINDGEN_EXTRA_CLANG_ARGS_x86_64-linux-android=--target=x86_64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/x86_64-linux-android" \
  cargo ndk "${TARGETS[@]}" -o "$OUT" build --release -p pidroid-core --lib "${FEATURES[@]}"
# pidroid-runtime is a cdylib too, so the core's build also writes a libpidroid_runtime.so, built with the core's
# features (no JNI entry; with test hooks, the hostile modes). Removed at once: the APK's copy is only ever the one
# its own build below writes.
for abi in "${ABI_LIST[@]}"; do
  rm -f "$OUT/$abi/libpidroid_runtime.so"
done
# The converter's library in its own build: its `jni` feature (the exported JNI entries) must not
# be unified into pidroid-core's build, so libpidroid_core.so never contains them.
cargo ndk "${TARGETS[@]}" -o "$OUT" build --release -p pidroid-convert --lib --features jni
# Codemode's VM library, likewise apart: pidroid-core links only the crate's wire format (no
# features), and only this build enables `vm` and `jni`. rquickjs needs bindgen here as well.
env "BINDGEN_EXTRA_CLANG_ARGS_aarch64-linux-android=--target=aarch64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/aarch64-linux-android" \
  "BINDGEN_EXTRA_CLANG_ARGS_x86_64-linux-android=--target=x86_64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/x86_64-linux-android" \
  cargo ndk "${TARGETS[@]}" -o "$OUT" build --release -p pidroid-codemode --lib --features jni
# The JS runtime's child library, likewise apart: pidroid-core links pidroid-runtime without its
# `jni` feature, and only this build enables it. Never `test-hooks`, in either APK: the hostile
# modes stay desktop-only (preflight F9).
env "BINDGEN_EXTRA_CLANG_ARGS_aarch64-linux-android=--target=aarch64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/aarch64-linux-android" \
  "BINDGEN_EXTRA_CLANG_ARGS_x86_64-linux-android=--target=x86_64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/x86_64-linux-android" \
  cargo ndk "${TARGETS[@]}" -o "$OUT" build --release -p pidroid-runtime --lib --features "$RUNTIME_FEATURES"
# cargo-ndk copies every cdylib a build writes, and Rolldown's dependency oxc_sourcemap is one
# (`liboxc_sourcemap-<hash>.so`, built by the converter's build above): it is no library of ours, and
# the APK must not carry it (scripts/release-check.sh fails if it does). Keep the four, and libc++_shared.so if
# cargo-ndk copied it (it does so only for a library that links the shared C++ runtime, which then needs it at load).
for abi in "${ABI_LIST[@]}"; do
  for f in "$OUT/$abi"/*; do
    case "$(basename "$f")" in
      libpidroid_core.so | libpidroid_convert.so | libpidroid_codemode.so | libpidroid_runtime.so | libc++_shared.so) ;;
      *) echo "build-android-libs: dropping $f (not one of our libraries)"; rm -f "$f" ;;
    esac
  done
done
