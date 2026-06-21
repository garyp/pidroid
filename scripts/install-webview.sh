#!/usr/bin/env bash
# install-webview.sh <APK_PATH>
#
# Installs a Google WebView APK on a running Android emulator/device and
# activates it as the system WebView provider. Requires adb on PATH and
# $ANDROID_HOME set (used to locate aapt2 for package-name verification).
#
# Usage:
#   ./scripts/install-webview.sh ci/webview/com.google.android.webview_148.0.7778.120-x86_64.apk
#
# Exits non-zero if any step fails. Prints step headers to stdout so callers
# (CI workflows, terminal) can follow progress.

set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <APK_PATH>" >&2
  exit 1
fi

APK_PATH="$1"

if [[ ! -f "$APK_PATH" ]]; then
  echo "ERROR: APK not found: $APK_PATH" >&2
  exit 1
fi

echo "=== Installing WebView APK: $APK_PATH ==="

# ---------------------------------------------------------------------------
# Step 1: root the device and wait for full boot
# ---------------------------------------------------------------------------
echo "--- Step 1: root + wait for boot ---"

# adb root can fail with "closed" immediately after boot if adbd hasn't
# finished its startup sequence. Retry a few times.
# Newer adb versions write "no devices/emulators found" to stdout (not
# stderr), so we capture both streams and match on the success strings.
i=0
while true; do
  OUT=$(adb root 2>&1) || true
  case "$OUT" in
    *"already running"*|*"restarting"*)
      break ;;
    *"production builds"*)
      # Non-rootable image (e.g. google_play / user build). CI uses google_apis
      # (userdebug) which does support root; local emulators may not. Warn and
      # continue — pm install and webviewupdate will fail later if root is
      # actually required by this device.
      echo "  WARNING: cannot root (production build) — proceeding without root"
      break ;;
  esac
  i=$((i+1))
  [[ "$i" -lt 15 ]] || { echo "ERROR: adb root failed after $i attempts: $OUT" >&2; exit 1; }
  echo "  adb root attempt $i ($OUT), retrying..."
  sleep 3
done

adb wait-for-device

# adb wait-for-device returns as soon as the device shows up in adb devices —
# before pm or webviewupdate are ready. Wait for the system to fully boot.
j=0
boot_completed=""
while [[ "$boot_completed" != "1" ]]; do
  boot_completed=$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r') || true
  [[ "$boot_completed" == "1" ]] && break
  j=$((j+1))
  [[ "$j" -lt 20 ]] || { echo "ERROR: timed out waiting for sys.boot_completed" >&2; exit 1; }
  echo "  waiting for boot_completed ($j/20)..."
  sleep 3
done
echo "  Device ready (sys.boot_completed=1)"

# ---------------------------------------------------------------------------
# Step 2: find the system WebView package name
# ---------------------------------------------------------------------------
echo "--- Step 2: find system WebView package name ---"
SYSTEM_PKG=$(adb shell dumpsys webviewupdate 2>/dev/null \
  | grep -oE "com\.[a-z.]+webview[a-z.]*" | head -1 || true)
echo "  System WebView package: '${SYSTEM_PKG}'"
if [[ -z "$SYSTEM_PKG" ]]; then
  echo "ERROR: could not determine system WebView package name" >&2
  exit 1
fi

# ---------------------------------------------------------------------------
# Step 3: verify the APK package name matches the system package
# ---------------------------------------------------------------------------
echo "--- Step 3: verify APK package name matches ---"
# aapt2/aapt are not always on PATH (e.g. in emulator script subshells that
# don't inherit setup-android's PATH additions). Use $ANDROID_HOME to find
# aapt2 explicitly. Fall back to parsing the filename, which is reliable
# because we control it (format: <package>_<version>-<abi>.apk).
AAPT2_BIN=$(find "${ANDROID_HOME:-$HOME/Android/Sdk}/build-tools" -name aapt2 -type f 2>/dev/null \
  | sort -rV | head -1 || true)
APK_PKG=""
if [[ -n "$AAPT2_BIN" ]]; then
  APK_PKG=$("$AAPT2_BIN" dump packagename "$APK_PATH" 2>/dev/null | tr -d '\r') || true
fi
if [[ -z "$APK_PKG" ]]; then
  APK_PKG=$(basename "$APK_PATH" | sed 's/_.*//')
fi
echo "  APK package name: '${APK_PKG}'"
if [[ -z "$APK_PKG" ]]; then
  echo "ERROR: could not extract APK package name" >&2
  exit 1
elif [[ "$APK_PKG" != "$SYSTEM_PKG" ]]; then
  echo "ERROR: APK package '${APK_PKG}' does not match system WebView '${SYSTEM_PKG}'" >&2
  echo "BLOCKED: install would fail with INSTALL_FAILED_UPDATE_INCOMPATIBLE" >&2
  exit 1
else
  echo "  Package names match: ${APK_PKG} == ${SYSTEM_PKG}"
fi

# ---------------------------------------------------------------------------
# Step 4: push APK to device scratch space
# ---------------------------------------------------------------------------
echo "--- Step 4: push APK to /data/local/tmp ---"
adb push "$APK_PATH" /data/local/tmp/google-webview.apk
echo "  Pushed: $(adb shell ls -la /data/local/tmp/google-webview.apk)"

# ---------------------------------------------------------------------------
# Step 5: install
# ---------------------------------------------------------------------------
echo "--- Step 5: pm install -r -d ---"
# -r = replace existing; -d = allow downgrade (system may ship a newer build).
#
# On a loaded CI emulator the package-manager binder connection can drop
# mid-install ("Failure calling service package: Broken pipe (32)"), and adb can
# briefly report the device offline right after boot. Both are transient, so
# retry a few times, re-confirming the device is online and booted between
# attempts. pm prints "Success" / "Failure ..." to stdout and does not always
# exit non-zero on a binder error, so match on the output explicitly rather than
# trusting the exit code alone.
install_ok=""
for attempt in 1 2 3 4 5; do
  # Bounded wait so a genuinely dead emulator fails fast instead of hanging the
  # job until its 90-minute timeout.
  timeout 120 adb wait-for-device || true
  boot=$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r') || true
  if [[ "$boot" != "1" ]]; then
    echo "  device not booted (sys.boot_completed='${boot:-}') before install attempt $attempt; waiting..."
    sleep 5
    continue
  fi
  OUT=$(adb shell pm install -r -d /data/local/tmp/google-webview.apk 2>&1) || true
  case "$OUT" in
    *Success*) install_ok="1"; break ;;
  esac
  echo "  pm install attempt $attempt failed: ${OUT:-<no output>}; retrying..."
  sleep 5
done
[[ -n "$install_ok" ]] || { echo "ERROR: pm install failed after retries" >&2; exit 1; }
echo "  pm install succeeded"
# pm install returns before the package manager database is fully committed.
# Racing into set-webview-implementation causes intermittent "provider not
# found" failures; wait for the database to settle.
sleep 5

# ---------------------------------------------------------------------------
# Step 6: activate as WebView provider
# ---------------------------------------------------------------------------
echo "--- Step 6: activate as WebView provider ---"
adb shell cmd webviewupdate set-webview-implementation "${SYSTEM_PKG}" || true

# ---------------------------------------------------------------------------
# Step 7: verify active WebView version meets the minimum (137 for JSPI)
# ---------------------------------------------------------------------------
# The provider switch is asynchronous: dumpsys keeps reporting the factory
# image's version as "Current WebView package" until the update service
# finishes the swap. On slow CI runners that can take well past a fixed
# 5-second sleep (nightly runs failed with "Current" still on the factory
# version while "Preferred" already showed the newly installed one), so poll
# until the version meets the minimum.
echo "--- Step 7: verify WebView >= 137 is active ---"
k=0
ACTIVE=""
WEBVIEW_VER=""
while true; do
  ACTIVE=$(adb shell dumpsys webviewupdate 2>/dev/null | grep "Current WebView package" || echo "")
  # Extract the leading numeric version component (e.g. "148" from "148.0.7778.120").
  # Numeric comparison never needs updating when Chromium bumps its major version.
  WEBVIEW_VER=$(echo "$ACTIVE" | grep -oE '[0-9]+\.[0-9]' | head -1 | cut -d'.' -f1)
  if [[ -n "$WEBVIEW_VER" && "$WEBVIEW_VER" -ge 137 ]]; then
    break
  fi
  k=$((k+1))
  if [[ "$k" -ge 20 ]]; then
    echo "--- Diagnostics ---"
    adb shell dumpsys webviewupdate 2>/dev/null | head -30 || true
    echo "ERROR: WebView '${WEBVIEW_VER:-unparseable}' < 137 after ${k} checks (need Chromium 137+ for JSPI)" >&2
    echo "  last dumpsys line: ${ACTIVE:-<no 'Current WebView package' line>}" >&2
    exit 1
  fi
  echo "  Current WebView not >= 137 yet (${ACTIVE:-pending}); retrying ($k/20)..."
  sleep 3
done
echo "$ACTIVE"
echo "  WebView version $WEBVIEW_VER >= 137, OK"
echo "=== WebView installation complete ==="
