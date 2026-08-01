#!/usr/bin/env bash
# Assert the built native library really links llama.cpp's `common_chat_*`.
#
#   bash scripts/check-llama-shim-symbols.sh [path/to/lib.so ...]
#
# With no arguments it inspects the libpidroid_lib.so copies the Android build
# just merged for packaging — Gradle's `merged_native_libs`, one per ABI. That
# directory and not src-tauri/target on purpose: when this runs via the npm
# post-hooks (see "Where this runs" below), it fires immediately after the
# build that populates that directory, so in that flow it reflects only the
# build that just ran, not some other ABI or an earlier branch. That is a
# property of the automated flow, not a standing guarantee of the directory
# itself — a manual invocation with no preceding build, or a Gradle
# merge-native-libs task that gets skipped as up-to-date, can still leave
# older .so files there. Pass a path explicitly to check anything else (a bare
# `cargo build --lib` output, say).
#
# NOT `stripped_native_libs`: `common_chat_*` are statically linked internal
# symbols, so a stripped library reports zero of everything and the check would
# pass vacuously.
#
# ## Why this exists — trap T5-A
#
# libpidroid_lib.so is a **cdylib**, and rustc passes no `-Wl,--no-undefined`
# for cdylibs. If nothing in tauri-plugin-local-llm referenced `llama_cpp_2`,
# rustc would drop the llama-cpp-2 / llama-cpp-sys-2 rlibs from the cdylib link
# line — and with them the `cargo:rustc-link-lib=static=llama-common` flag the
# sys build script emits. The link then SUCCEEDS SILENTLY with every
# `common_chat_*` symbol undefined, and the failure surfaces only as a `dlopen`
# error on device, at model-load time, far from its cause.
#
# The Task 4 spike produced exactly that: a 487 KB .so with four undefined
# symbols and exit status 0, where the correct build is 4.88 MB with zero.
# See docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md §2.3.
#
# Three assertions, because "zero undefined" alone passes vacuously if the shim
# was never linked at all:
#
#   1. undefined common_chat_*  == 0   (the trap itself)
#   2. defined   common_chat_*   > 0   (libllama-common.a really came along)
#   3. defined   pidroid_chat_*  > 0   (our shim really came along)
#
# ## Where this runs
#
# Automatically, via the npm `post*` hooks on `test:android:build` and
# `build:apk` — which is also how CI's android-build.yml apk-build job picks it
# up. A one-off manual check would not survive the next refactor.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# --- locate llvm-nm --------------------------------------------------------
# The NDK's copy handles both host and Android objects; prefer it, because the
# thing we are checking is usually an Android .so. `nm` from binutils is the
# last resort — it demangles with -C too, and the greps below are on the
# demangled C++ names.
find_nm() {
  local candidates=()
  [ -n "${NDK_HOME:-}" ] && candidates+=("$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm")
  [ -n "${ANDROID_NDK_ROOT:-}" ] && candidates+=("$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm")
  for candidate in "${candidates[@]}"; do
    [ -x "$candidate" ] && { echo "$candidate"; return 0; }
  done
  for candidate in llvm-nm nm; do
    command -v "$candidate" >/dev/null 2>&1 && { command -v "$candidate"; return 0; }
  done
  echo "!! no llvm-nm or nm found. Run 'source scripts/android-env.sh' first," >&2
  echo "   or install binutils." >&2
  return 1
}

NM="$(find_nm)"

# --- collect libraries -----------------------------------------------------
DEFAULT_SEARCH_DIR="$REPO_ROOT/src-tauri/gen/android/app/build/intermediates/merged_native_libs"

LIBS=()
if [ "$#" -gt 0 ]; then
  LIBS=("$@")
else
  while IFS= read -r found; do
    LIBS+=("$found")
  done < <(find "$DEFAULT_SEARCH_DIR" -name 'libpidroid_lib.so' -type f 2>/dev/null | sort)
fi

if [ "${#LIBS[@]}" -eq 0 ]; then
  # Deliberately fatal. A silent "nothing to check" is exactly how this guard
  # would rot: the .so is always produced by the builds that invoke this.
  echo "!! no libpidroid_lib.so found under" >&2
  echo "   $DEFAULT_SEARCH_DIR" >&2
  echo "   Build one first (npm run test:android:build), or pass a path explicitly." >&2
  exit 1
fi

# --- check -----------------------------------------------------------------
status=0
for lib in "${LIBS[@]}"; do
  undefined_chat="$("$NM" -C --undefined-only "$lib" 2>/dev/null | grep -c 'common_chat_' || true)"
  defined_chat="$("$NM" -C --defined-only "$lib" 2>/dev/null | grep -c 'common_chat_' || true)"
  defined_shim="$("$NM" -C --defined-only "$lib" 2>/dev/null | grep -c 'pidroid_chat_' || true)"

  printf '%s\n' "$lib"
  printf '  undefined common_chat_* : %s (must be 0)\n' "$undefined_chat"
  printf '  defined   common_chat_* : %s (must be > 0)\n' "$defined_chat"
  printf '  defined   pidroid_chat_*: %s (must be > 0)\n' "$defined_shim"

  if [ "$undefined_chat" -ne 0 ]; then
    echo "!! DANGLING common_chat_* symbols — this .so would fail at dlopen on device." >&2
    echo "   Cause is almost always that nothing in the cdylib's link graph references" >&2
    echo "   llama_cpp_2, so rustc dropped the rlibs and the llama-common link flag." >&2
    "$NM" -C --undefined-only "$lib" | grep 'common_chat_' >&2 || true
    status=1
  fi
  if [ "$defined_chat" -eq 0 ] || [ "$defined_shim" -eq 0 ]; then
    echo "!! the chat shim is not in this .so at all, so the check above proves nothing." >&2
    echo "   Expected libllama-common.a and shim/chat_shim.cpp to be linked in." >&2
    status=1
  fi
done

if [ "$status" -eq 0 ]; then
  if [ "${#LIBS[@]}" -eq 1 ]; then
    echo "OK: 1 library links the common_chat_* shim cleanly."
  else
    echo "OK: ${#LIBS[@]} libraries link the common_chat_* shim cleanly."
  fi
fi
exit "$status"
