#!/usr/bin/env bash
# Install the Android toolchain needed to build and check this project.
#
#   bash scripts/setup-android-env.sh          # SDK + NDK + JDK + cmake/libclang
#   bash scripts/setup-android-env.sh --with-playwright   # …and a matching Chromium
#
# Then, in each shell that needs it:
#
#   source scripts/android-env.sh
#
# ## Who this is for
#
# Fresh containers — notably the Claude Code web/remote sandbox, which starts
# with no Android SDK, no NDK, and a Playwright browser that does not match the
# pinned @playwright/test. That is a bare container, not a restriction: outbound
# HTTPS works and you have root. Only the *emulator* is genuinely unavailable
# there (no KVM), so `npm run test:android` stays out of reach while everything
# short of it — including the full APK build — works.
#
# Idempotent: every step checks for what it installs, so re-running is cheap and
# safe. Versions come from scripts/android-versions.env; change them there.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
# shellcheck source=./android-versions.env
. "$SCRIPT_DIR/android-versions.env"

WITH_PLAYWRIGHT=0
for arg in "$@"; do
  case "$arg" in
    --with-playwright) WITH_PLAYWRIGHT=1 ;;
    # Print the comment header and stop at the first non-comment line, so this
    # cannot drift out of sync with the header's length again.
    -h|--help) sed -n '2,${/^#/!q;p;}' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
SDKMANAGER="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"

log() { printf '\n=== %s\n' "$*"; }

# --- apt packages ----------------------------------------------------------
# rsync: scripts/sync-android-sources.sh needs it, and `npm run android:init`
#   fails late and confusingly without it.
# unzip: for the cmdline-tools archive below.
# openjdk: Gradle. Not assumed present — the whole premise here is a bare container.
# cmake and libclang are hard prerequisites of llama-cpp-sys-2: it compiles
# llama.cpp from source via CMake and generates bindings with bindgen 0.72.
# Neither is implied by the Android SDK/NDK install.
#   - cmake also needs a *host* C++ compiler for its own configure probes, which
#     build-essential supplies; the NDK's clang only covers the Android target.
#   - bindgen dlopen()s libclang.so at runtime, so the -dev package (which ships
#     the unversioned symlink) is the one that matters, not the clang binary.
# ninja-build is small and, once selected, roughly halves the cold CMake
# stage — the single slowest step in an Android build here. Installing the
# package alone does not select it, though: cmake defaults to Unix Makefiles
# unless CMAKE_GENERATOR is set, which scripts/android-env.sh does (source
# that after this script, before building).
MISSING_PKGS=()
command -v rsync >/dev/null 2>&1 || MISSING_PKGS+=(rsync)
command -v unzip >/dev/null 2>&1 || MISSING_PKGS+=(unzip)
command -v javac >/dev/null 2>&1 || MISSING_PKGS+=("openjdk-${JDK_VERSION}-jdk")
command -v cmake >/dev/null 2>&1 || MISSING_PKGS+=(cmake)
command -v ninja >/dev/null 2>&1 || MISSING_PKGS+=(ninja-build)
command -v c++ >/dev/null 2>&1 || MISSING_PKGS+=(build-essential)
# No command to probe for: check for the shared object bindgen loads.
ls /usr/lib/*/libclang.so* /usr/lib/libclang.so* >/dev/null 2>&1 || MISSING_PKGS+=(libclang-dev)

if [ ${#MISSING_PKGS[@]} -gt 0 ]; then
  log "Installing: ${MISSING_PKGS[*]}"
  if [ "$(id -u)" -eq 0 ]; then SUDO=""; else SUDO="sudo"; fi
  $SUDO apt-get update -qq
  $SUDO apt-get install -y -qq "${MISSING_PKGS[@]}"
else
  log "apt packages already present (rsync, unzip, javac, cmake, ninja, libclang)"
fi

# --- Android command-line tools -------------------------------------------
if [ -x "$SDKMANAGER" ]; then
  log "cmdline-tools already installed at $ANDROID_HOME/cmdline-tools/latest"
else
  log "Installing Android command-line tools ($ANDROID_CMDLINE_TOOLS_ZIP)"
  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT
  curl -fsSL --retry 3 -o "$TMP_DIR/cmdtools.zip" \
    "https://dl.google.com/android/repository/$ANDROID_CMDLINE_TOOLS_ZIP"
  echo "${ANDROID_CMDLINE_TOOLS_SHA256}  $TMP_DIR/cmdtools.zip" | sha256sum -c - >/dev/null || {
    echo "!! checksum mismatch for $ANDROID_CMDLINE_TOOLS_ZIP" >&2
    echo "   expected ${ANDROID_CMDLINE_TOOLS_SHA256}" >&2
    echo "   got      $(sha256sum < "$TMP_DIR/cmdtools.zip" | cut -d' ' -f1)" >&2
    exit 1
  }
  unzip -q "$TMP_DIR/cmdtools.zip" -d "$TMP_DIR/extracted"
  mkdir -p "$ANDROID_HOME/cmdline-tools"
  rm -rf "$ANDROID_HOME/cmdline-tools/latest"
  # The zip contains a top-level `cmdline-tools/`; sdkmanager requires it to be
  # installed as `cmdline-tools/latest/` or it cannot find its own libs.
  mv "$TMP_DIR/extracted/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
  yes | "$SDKMANAGER" --licenses >/dev/null 2>&1 || true
fi

# --- SDK packages ----------------------------------------------------------
# sdkmanager is a no-op for anything already installed, so this is safe to re-run.
log "Installing SDK packages (platform ${ANDROID_PLATFORM}, build-tools ${ANDROID_BUILD_TOOLS}, NDK ${ANDROID_NDK_VERSION})"
echo "    (a few hundred MB on a cold container — mostly the NDK)"
# Log to a file rather than piping: sdkmanager's progress bars need filtering,
# but `cmd | grep -v ... || true` (the obvious form) swallows sdkmanager's own
# exit status along with grep's "filtered everything" 1 — so a failed platform
# or build-tools install would print "Done" and be caught only much later, if
# at all. Keep the full log so the error text survives for diagnosis.
SDK_LOG="$(mktemp)"
if ! "$SDKMANAGER" \
  "platform-tools" \
  "platforms;android-${ANDROID_PLATFORM}" \
  "build-tools;${ANDROID_BUILD_TOOLS}" \
  "ndk;${ANDROID_NDK_VERSION}" \
  > "$SDK_LOG" 2>&1
then
  echo "!! sdkmanager failed:" >&2
  tr '\r' '\n' < "$SDK_LOG" | grep -vE '^\[=*>? *\]|^$' | tail -20 >&2
  rm -f "$SDK_LOG"
  exit 1
fi
tr '\r' '\n' < "$SDK_LOG" | grep -vE '^\[=*>? *\]|^$' | tail -3 || true
rm -f "$SDK_LOG"

# --- Rust targets ----------------------------------------------------------
if command -v rustup >/dev/null 2>&1; then
  log "Adding Rust Android targets"
  rustup target add aarch64-linux-android x86_64-linux-android
else
  echo "!! rustup not found — install Rust, then:"
  echo "   rustup target add aarch64-linux-android x86_64-linux-android"
fi

# --- Playwright (optional) -------------------------------------------------
if [ "$WITH_PLAYWRIGHT" -eq 1 ]; then
  log "Installing the Chromium build that matches the pinned @playwright/test"
  if [ ! -d "$REPO_ROOT/node_modules/@playwright/test" ]; then
    # Without the local install, `npx` fetches whatever playwright is current
    # from the registry and installs a Chromium for THAT version — the exact
    # mismatch this flag exists to avoid.
    echo "!! node_modules/@playwright/test is missing; run 'npm install' first," >&2
    echo "   then re-run with --with-playwright." >&2
    exit 1
  fi
  ( cd "$REPO_ROOT" && npx playwright install chromium )
fi

# --- Verify ----------------------------------------------------------------
log "Verifying"

# Assert the install produced what sdkmanager claimed. This runs BEFORE sourcing
# android-env.sh, which deliberately unsets the version vars so it leaves nothing
# behind in a caller's shell — including this one.
INSTALLED_SUMMARY="android-${ANDROID_PLATFORM}, build-tools ${ANDROID_BUILD_TOOLS}"
for required in \
  "$ANDROID_HOME/platforms/android-${ANDROID_PLATFORM}" \
  "$ANDROID_HOME/build-tools/${ANDROID_BUILD_TOOLS}"
do
  if [ ! -d "$required" ]; then
    echo "!! expected $required after install — sdkmanager reported success but did not produce it" >&2
    exit 1
  fi
done

# shellcheck source=./android-env.sh
PIDROID_ANDROID_ENV_QUIET=1 . "$SCRIPT_DIR/android-env.sh"

echo "  SDK       $ANDROID_HOME"
echo "  platform  $INSTALLED_SUMMARY"
echo "  NDK       $NDK_HOME"
echo "  JAVA_HOME ${JAVA_HOME:-<not found>}"
# shellcheck disable=SC2154  # exported dynamically by android-env.sh's target loop
echo "  clang     $(basename "${CC_aarch64_linux_android}")"

cat <<EOF

Done. In each shell that builds Android:

    source scripts/android-env.sh

Then, in ascending cost:

    cargo check --manifest-path src-tauri/Cargo.toml --target aarch64-linux-android
        ~2 min. Type-checks the #[cfg(target_os = "android")] code — a plain host
        cargo check skips it entirely and proves nothing about the JNI layer.

    npm install && npm run android:init
        Regenerates the gitignored src-tauri/gen/. Needed once per checkout.

    npm run test:android:build
        ~10 min. Also compiles the Kotlin and links resources, so it catches
        manifest / res/ / @JvmStatic breakage.

    npm run test:android
        Needs a running emulator. Unavailable in the Claude Code web sandbox
        (no KVM) — that one really is blocked; everything above is not.
EOF
