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

if [ -n "${ANDROID_HOME:-}" ] && [ -n "${ANDROID_NDK_HOME:-}" ]; then
  # Builds the Rust core for x86_64 in both feature sets (debug: test-hooks; release: none)
  # through scripts/build-android-libs.sh; arm64 is built by the default-ABI APK builds (Q14).
  echo "== android: unit tests and both APKs (x86_64) =="
  cd "$ROOT/android"
  ./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest :app:assembleDebug :app:assembleRelease
  # Not `grep -q`: it exits at the first match, and unzip's SIGPIPE then fails the pipeline.
  unzip -l app/build/outputs/apk/release/app-release.apk | grep lib/x86_64/libpidroid_core.so >/dev/null

  echo "== android: the device build's library has no test-hook entry points =="
  so="$(mktemp)"
  trap 'rm -f "$so"' EXIT
  unzip -p app/build/outputs/apk/release/app-release.apk lib/x86_64/libpidroid_core.so >"$so"
  syms="$("$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm" -D --defined-only "$so")"
  # The positive check proves llvm-nm read the exports at all.
  grep Java_app_pidroid_core_Native_init <<<"$syms" >/dev/null
  if grep Java_app_pidroid_debug_ <<<"$syms"; then
    echo "FAIL: the release libpidroid_core.so exports debug (test-hooks) JNI symbols" >&2
    exit 1
  fi
  echo "== all steps passed =="
else
  echo "SKIPPED: Android build (ANDROID_HOME or ANDROID_NDK_HOME unset); jni/ not compiled" >&2
  echo "== all non-Android steps passed; Android SKIPPED =="
fi
