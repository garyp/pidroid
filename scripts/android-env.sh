#!/usr/bin/env bash
# Export the environment cargo/tauri need to cross-compile for Android.
#
#   source scripts/android-env.sh
#   cargo check --target aarch64-linux-android
#   npm run test:android:build
#
# SOURCE this, don't execute it — it only sets variables.
#
# ## Why this exists
#
# The Tauri CLI derives the cross-compile env (TARGET_CC,
# CARGO_TARGET_<TRIPLE>_LINKER, …) from NDK_HOME before it spawns cargo, so
# `tauri android build` works with nothing exported beyond ANDROID_HOME/NDK_HOME.
# Invoking cargo directly — `cargo check --target aarch64-linux-android`, which
# is the only way to type-check the #[cfg(target_os = "android")] code without a
# full ~15-20 min APK build — means nothing sets that env, and cc-rs fails on the
# first C dependency with `ToolNotFound: aarch64-linux-android-clang`.
#
# This file closes that gap, and sets NDK_HOME/ANDROID_HOME too, so sourcing it
# also satisfies the Tauri path. One env for both.
#
# Works both on a developer/agent machine (where setup-android-env.sh installed a
# pinned NDK) and on a GitHub runner (where the image preinstalls a different
# one) — see the NDK resolution order below.

# Not `set -e`: this file is sourced, and killing the caller's shell on a missed
# lookup would be hostile. Failures are reported and signalled via the return code.
_pidroid_env_dir="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"

# shellcheck source=./android-versions.env
. "$_pidroid_env_dir/android-versions.env"

# --- SDK -------------------------------------------------------------------
export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
export ANDROID_SDK_ROOT="$ANDROID_HOME"

# --- NDK -------------------------------------------------------------------
# Resolution order, most specific first:
#   1. the pinned version, if setup-android-env.sh installed it
#   2. ANDROID_NDK_ROOT / ANDROID_NDK_HOME, which the GitHub runner images set
#   3. the highest version under $ANDROID_HOME/ndk
_pidroid_ndk=""
if [ -d "$ANDROID_HOME/ndk/$ANDROID_NDK_VERSION" ]; then
  _pidroid_ndk="$ANDROID_HOME/ndk/$ANDROID_NDK_VERSION"
elif [ -n "${ANDROID_NDK_ROOT:-}" ] && [ -d "${ANDROID_NDK_ROOT:-}" ]; then
  _pidroid_ndk="$ANDROID_NDK_ROOT"
elif [ -n "${ANDROID_NDK_HOME:-}" ] && [ -d "${ANDROID_NDK_HOME:-}" ]; then
  _pidroid_ndk="$ANDROID_NDK_HOME"
elif [ -d "$ANDROID_HOME/ndk" ]; then
  _pidroid_ndk="$ANDROID_HOME/ndk/$(ls -1 "$ANDROID_HOME/ndk" | sort -V | tail -1)"
fi

if [ -z "$_pidroid_ndk" ] || [ ! -d "$_pidroid_ndk" ]; then
  echo "android-env: no NDK found. Looked for $ANDROID_HOME/ndk/$ANDROID_NDK_VERSION," >&2
  echo "  \$ANDROID_NDK_ROOT, \$ANDROID_NDK_HOME, and anything under $ANDROID_HOME/ndk." >&2
  echo "  Run scripts/setup-android-env.sh to install one." >&2
  return 1 2>/dev/null || exit 1
fi

export NDK_HOME="$_pidroid_ndk"
export ANDROID_NDK_ROOT="$_pidroid_ndk"
_pidroid_ndk_bin="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"

# The wrapper name encodes the API level, so this is where a wrong
# ANDROID_MIN_SDK surfaces. Fail here with the available wrappers listed rather
# than letting cc-rs report a confusing "tool not found" three minutes into a build.
if [ ! -x "$_pidroid_ndk_bin/aarch64-linux-android${ANDROID_MIN_SDK}-clang" ]; then
  echo "android-env: no aarch64-linux-android${ANDROID_MIN_SDK}-clang in $_pidroid_ndk_bin" >&2
  echo "  ANDROID_MIN_SDK=${ANDROID_MIN_SDK} (scripts/android-versions.env) may not be" >&2
  echo "  supported by this NDK. Available aarch64 wrappers:" >&2
  for _pidroid_wrapper in "$_pidroid_ndk_bin"/aarch64-linux-android[0-9]*-clang; do
    [ -e "$_pidroid_wrapper" ] && basename "$_pidroid_wrapper" >&2
  done
  return 1 2>/dev/null || exit 1
fi

# --- JDK -------------------------------------------------------------------
# Discovered rather than hardcoded: the path differs across distros, and
# package.json's `${JAVA_HOME:-/usr/lib64/jvm/...}` default is wrong on Debian
# and Ubuntu. An already-set JAVA_HOME always wins.
if [ -z "${JAVA_HOME:-}" ]; then
  for _pidroid_jdk in \
    "/usr/lib/jvm/java-${JDK_VERSION}-openjdk-amd64" \
    "/usr/lib/jvm/java-${JDK_VERSION}-openjdk" \
    "/usr/lib64/jvm/java-${JDK_VERSION}-openjdk-${JDK_VERSION}" \
    "/usr/lib/jvm/temurin-${JDK_VERSION}-jdk-amd64"
  do
    if [ -x "$_pidroid_jdk/bin/javac" ]; then
      export JAVA_HOME="$_pidroid_jdk"
      break
    fi
  done
fi
if [ -z "${JAVA_HOME:-}" ] && command -v javac >/dev/null 2>&1; then
  # Last resort: walk back from the javac on PATH (…/bin/javac -> …).
  JAVA_HOME="$(dirname "$(dirname "$(readlink -f "$(command -v javac)")")")"
  export JAVA_HOME
fi

# --- cargo cross-compilation ----------------------------------------------
export PATH="$_pidroid_ndk_bin:$ANDROID_HOME/platform-tools:$PATH"

for _pidroid_target in aarch64 x86_64; do
  _pidroid_upper="$(echo "$_pidroid_target" | tr '[:lower:]' '[:upper:]')"
  export "CC_${_pidroid_target}_linux_android=$_pidroid_ndk_bin/${_pidroid_target}-linux-android${ANDROID_MIN_SDK}-clang"
  export "CXX_${_pidroid_target}_linux_android=$_pidroid_ndk_bin/${_pidroid_target}-linux-android${ANDROID_MIN_SDK}-clang++"
  export "AR_${_pidroid_target}_linux_android=$_pidroid_ndk_bin/llvm-ar"
  export "CARGO_TARGET_${_pidroid_upper}_LINUX_ANDROID_LINKER=$_pidroid_ndk_bin/${_pidroid_target}-linux-android${ANDROID_MIN_SDK}-clang"
done

if [ -n "${PIDROID_ANDROID_ENV_QUIET:-}" ]; then :; else
  echo "android-env: SDK=$ANDROID_HOME"
  echo "android-env: NDK=$NDK_HOME (minSdk $ANDROID_MIN_SDK wrappers)"
  echo "android-env: JAVA_HOME=${JAVA_HOME:-<not found>}"
fi

unset _pidroid_env_dir _pidroid_ndk _pidroid_ndk_bin _pidroid_target _pidroid_upper _pidroid_jdk _pidroid_wrapper
