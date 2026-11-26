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
else
  echo "SKIPPED: Android build (ANDROID_HOME or ANDROID_NDK_HOME unset); jni/ not compiled" >&2
fi
echo "== all steps passed =="
