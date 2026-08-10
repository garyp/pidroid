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

# Bash only: BASH_SOURCE has no portable equivalent, and under dash the array
# subscript is a "Bad substitution" that degrades into sourcing a versions file
# relative to the caller's cwd. Say so rather than half-working.
if [ -z "${BASH_VERSION:-}" ]; then
  echo "android-env: must be sourced with bash (got ${0##*/})" >&2
  return 1 2>/dev/null || exit 1
fi

# Executing this instead of sourcing it exports into a shell that immediately
# exits — a silent no-op that looks like success.
if ! (return 0 2>/dev/null); then
  echo "android-env: source this file, don't execute it:" >&2
  echo "    source scripts/android-env.sh" >&2
  exit 1
fi

_pidroid_env_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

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
  # Version-sorted pick of whatever is installed. Parsing `ls` is safe here (SDK
  # version dirs are [0-9.] only), but an EMPTY ndk/ yields "" and would build a
  # path ending in "ndk/", which is a real directory — so the "no NDK" guard
  # below would pass and the user would get a misleading "wrong minSdk" error.
  _pidroid_ndk_latest="$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -V | tail -1)"
  [ -n "$_pidroid_ndk_latest" ] && _pidroid_ndk="$ANDROID_HOME/ndk/$_pidroid_ndk_latest"
fi

if [ -z "$_pidroid_ndk" ] || [ ! -d "$_pidroid_ndk" ]; then
  echo "android-env: no NDK found. Looked for $ANDROID_HOME/ndk/$ANDROID_NDK_VERSION," >&2
  echo "  \$ANDROID_NDK_ROOT, \$ANDROID_NDK_HOME, and anything under $ANDROID_HOME/ndk." >&2
  echo "  Run scripts/setup-android-env.sh to install one." >&2
  return 1 2>/dev/null || exit 1
fi

export NDK_HOME="$_pidroid_ndk"
# ANDROID_NDK_ROOT is NOT redundant with NDK_HOME, and is load-bearing for any
# crate whose build script drives CMake. cargo_mobile2 sets NDK_HOME (plus
# TARGET_CC/TARGET_CXX/TARGET_AR) and nothing else, but a CMake sub-build has to
# locate the NDK's own android.toolchain.cmake by path — and the crates that do
# this read ANDROID_NDK / NDK_ROOT / ANDROID_NDK_ROOT, never NDK_HOME. The
# 2026-07-31 llama.cpp spike hit exactly this: llama-cpp-sys-2's build.rs
# panics with "Android NDK not found" without it, while its *bindgen* stage
# succeeds (it has an extra ANDROID_HOME/ndk auto-detect fallback the CMake
# stage lacks), so the failure looks unrelated to the NDK being present.
# tests/android-versions-consistency.test.ts asserts this export so it stays a
# contract rather than a happy accident.
# See docs/superpowers/decisions/2026-07-31-llama-cpp-android-build-spike.md §2.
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
# Only platform-tools (adb) goes on PATH, and only once.
#
# The NDK bin dir deliberately does NOT: it contains bare `clang`, `clang++`,
# `ld` and `lld`, so prepending it makes every unqualified toolchain lookup in
# that shell resolve to the Android cross-compiler — including host builds and
# any crate whose build script shells out to `clang` by name. The exports below
# are absolute paths, so nothing needs it on PATH.
case ":$PATH:" in
  *":$ANDROID_HOME/platform-tools:"*) ;;
  *) export PATH="$ANDROID_HOME/platform-tools:$PATH" ;;
esac

for _pidroid_target in aarch64 x86_64; do
  _pidroid_upper="$(echo "$_pidroid_target" | tr '[:lower:]' '[:upper:]')"
  export "CC_${_pidroid_target}_linux_android=$_pidroid_ndk_bin/${_pidroid_target}-linux-android${ANDROID_MIN_SDK}-clang"
  export "CXX_${_pidroid_target}_linux_android=$_pidroid_ndk_bin/${_pidroid_target}-linux-android${ANDROID_MIN_SDK}-clang++"
  export "AR_${_pidroid_target}_linux_android=$_pidroid_ndk_bin/llvm-ar"
  export "CARGO_TARGET_${_pidroid_upper}_LINUX_ANDROID_LINKER=$_pidroid_ndk_bin/${_pidroid_target}-linux-android${ANDROID_MIN_SDK}-clang"
done

# --- CMake generator (llama-cpp-sys-2) --------------------------------------
# The `cmake` crate reads the CMAKE_GENERATOR env var when the dependent
# crate's own build.rs doesn't call .generator() explicitly (llama-cpp-sys-2's
# does not), and falls back to "Unix Makefiles" otherwise. Setting it here is
# what actually makes the ninja-build package installed by
# setup-android-env.sh / the CI apt steps do anything — without this, cmake
# always picked Unix Makefiles regardless of what was on PATH. Every path that
# sources this file (a developer/agent shell, and android-build.yml's
# cargo-check-android and apk-build jobs) picks this up; workflows that build
# without sourcing it (android.yml, build-apk.yml) still install ninja-build
# but do not currently set this, so CMake falls back to Unix Makefiles there
# — see the comments on those jobs' "Install llama.cpp build prerequisites"
# steps.
export CMAKE_GENERATOR=Ninja

if [ -n "${PIDROID_ANDROID_ENV_QUIET:-}" ]; then :; else
  echo "android-env: SDK=$ANDROID_HOME"
  echo "android-env: NDK=$NDK_HOME (minSdk $ANDROID_MIN_SDK wrappers)"
  echo "android-env: JAVA_HOME=${JAVA_HOME:-<not found>}"
fi

# Leave nothing behind: the _pidroid_* helpers AND the version vars read from
# android-versions.env (JDK_VERSION in particular is generic enough to collide
# with something in the caller's shell).
unset _pidroid_env_dir _pidroid_ndk _pidroid_ndk_bin _pidroid_ndk_latest \
  _pidroid_target _pidroid_upper _pidroid_jdk _pidroid_wrapper \
  ANDROID_PLATFORM ANDROID_MIN_SDK ANDROID_BUILD_TOOLS ANDROID_NDK_VERSION \
  ANDROID_CMDLINE_TOOLS_ZIP JDK_VERSION
