#!/usr/bin/env bash
# The single test entry point: every task's verification step runs this.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

echo "== runtime-js =="
cd "$ROOT/runtime-js"
npm ci
npm run typecheck
npm test
npm run build
npm run build:conformance
npm run intl-audit

echo "== core: no test hooks =="
cd "$ROOT/core"
cargo test -p pidroid-core

echo "== core: workspace with test hooks =="
cargo test --workspace --features pidroid-core/test-hooks

if [ -n "${ANDROID_NDK_HOME:-}" ]; then
  echo "== core: Android check (jni.rs), with and without test hooks =="
  HOST_TAG="$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)"
  LLVM="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG"
  if [ ! -d "$LLVM" ]; then
    # Most NDKs ship x86_64 host tools only (emulated on arm64 hosts).
    LLVM="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64"
  fi
  SYSROOT="$LLVM/sysroot"
  export LIBCLANG_PATH="${LIBCLANG_PATH:-$LLVM/lib}"
  for features in "" "--features test-hooks"; do
    # shellcheck disable=SC2086 # $features is empty or one flag and its value
    env "BINDGEN_EXTRA_CLANG_ARGS_aarch64-linux-android=--target=aarch64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/aarch64-linux-android" \
    "BINDGEN_EXTRA_CLANG_ARGS_x86_64-linux-android=--target=x86_64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/x86_64-linux-android" \
      cargo ndk -t arm64-v8a check -p pidroid-core $features
  done
else
  echo "SKIPPED: Android check (ANDROID_NDK_HOME unset); jni.rs not compiled" >&2
fi
echo "== all steps passed =="
