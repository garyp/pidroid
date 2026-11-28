#!/usr/bin/env bash
# Runs the debug APK's in-app self-tests on a run.cloud Android emulator.
#
#   scripts/emulator-selftest.sh <suite>                    # `all` or a suite name, e.g. `core`
#     suites in `all`: core, saf, notify, device, html, images, restore, lifecycle; on their own: perf, htmlperf,
#     imageperf (uploads every *.jpg/*.png in $PIDROID_IMAGEPERF_DIR to the gallery first)
#   scripts/emulator-selftest.sh ui                         # the Flutter UI test (below)
#   scripts/emulator-selftest.sh --after-terminate <suite>  # stop the app first (Q7)
#
# Builds the debug APK for x86_64, pushes it with `runcloud asset push`, creates an emulator
# with it installed, grants POST_NOTIFICATIONS, launches the app, opens pidroid-debug://selftest/<suite>, follows logcat
# until `SELFTEST DONE` (printing the `PidroidTest` lines), then deletes the emulator.
# Suite `ui` is the emulator UI test instead (plan 1c Task 10): the debug APK is built with
# ui/integration_test/app_test.dart as its Dart entry point (and the Home fixture
# integration_test/fixtures/hello_surface.json, base64, as the define PIDROID_HELLO_SURFACE); the
# app is launched with no deep link, runs the tests at once and logs them under the tag
# `flutter` (`flutter : PidroidTest <line>`, C15). Same pass/fail rules.
# `--after-terminate` runs `terminate-app` and `launch-app` before the deep link, so the run's
# `last exit: reason=<n> <description>` line records how a terminate shows up (for the README;
# not a test). Exits non-zero on any FAIL, on a missing DONE line, on a DONE line whose
# passed + failed is not its expected test count (a test lost across a resume), on a crash of the app
# (a FATAL EXCEPTION or a fatal signal), or 25 minutes after the launch.
#
# The runcloud CLI (pinned) is installed into $RUNCLOUD_DIR (default ~/.cache/pidroid-runcloud).
# Needs ANDROID_HOME and Flutter (the toolchain in ui/android/README.md) and RUN_CLOUD_API_KEY; in a
# Claude cloud session the proxy injects the real key, so a dummy one is set (CLAUDE.md).
set -euo pipefail

AFTER_TERMINATE=
if [ "${1:-}" = "--after-terminate" ]; then
  AFTER_TERMINATE=1
  shift
fi
if [ $# -ne 1 ]; then
  echo "usage: $0 [--after-terminate] <suite>" >&2
  exit 2
fi
SUITE="$1"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUNCLOUD_VERSION=0.2.232
RUNCLOUD_DIR="${RUNCLOUD_DIR:-$HOME/.cache/pidroid-runcloud}"
TIMEOUT_S=$((25 * 60)) # from the launch
PACKAGE=app.pidroid.debug

if [ -f /root/.ccr/ca-bundle.crt ]; then
  # A Claude cloud session: Node's fetch must use the proxy, which holds the real key.
  export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt
  export RUN_CLOUD_API_KEY="${RUN_CLOUD_API_KEY:-rc_dummy}"
fi
: "${RUN_CLOUD_API_KEY:?set RUN_CLOUD_API_KEY}"

RC="$RUNCLOUD_DIR/node_modules/.bin/runcloud"
if [ ! -x "$RC" ]; then
  mkdir -p "$RUNCLOUD_DIR"
  npm i --prefix "$RUNCLOUD_DIR" "runcloud@$RUNCLOUD_VERSION" >&2
fi

if ! command -v flutter >/dev/null; then
  echo "FAIL: flutter is not on PATH: run scripts/install-flutter.sh" >&2
  exit 1
fi
echo "== build the debug APK (x86_64) ==" >&2
# The Flutter Gradle plugin loader reads ui/.flutter-plugins-dependencies (C10).
(cd "$ROOT/ui" && flutter pub get >&2)
GRADLE_ARGS=(-q -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64)
if [ "$SUITE" = ui ]; then
  # Dart defines go to the Flutter Gradle plugin as base64 `KEY=VALUE` entries; the value is
  # base64 itself, so no comma can split it.
  FIXTURE_B64="$(base64 -w0 "$ROOT/ui/integration_test/fixtures/hello_surface.json")"
  GRADLE_ARGS+=(-Ptarget=integration_test/app_test.dart
    "-Pdart-defines=$(printf 'PIDROID_HELLO_SURFACE=%s' "$FIXTURE_B64" | base64 -w0)")
fi
(cd "$ROOT/ui/android" && ./gradlew "${GRADLE_ARGS[@]}" :app:assembleDebug)
APK="$ROOT/ui/android/app/build/outputs/apk/debug/app-debug.apk"

echo "== push $APK ==" >&2
ASSET="$("$RC" asset push --name pidroid-debug --json "$APK" | node -e '
  const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
  const id = j.id ?? j.assetId ?? j.asset?.id;
  if (!id) { console.error("no asset id in " + JSON.stringify(j)); process.exit(1); }
  console.log(id);')"
echo "asset $ASSET" >&2

echo "== create the emulator ==" >&2
# The default inactivity timeout (60 s) ends the session while a test waits for an alarm.
EMU="$("$RC" android create --install-asset "$ASSET" --hard-timeout 30m --inactivity-timeout 10m --json | node -e '
  const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
  const id = j.id ?? j.sessionId ?? j.session?.id;
  if (!id) { console.error("no session id in " + JSON.stringify(j)); process.exit(1); }
  console.log(id);')"
echo "emulator $EMU" >&2
LOG="$(mktemp)"
cleanup() {
  if [ -n "${LOGS_PID:-}" ]; then kill "$LOGS_PID" 2>/dev/null || true; fi
  echo "== delete the emulator $EMU ==" >&2
  "$RC" android delete "$EMU" >&2 || echo "WARNING: delete $EMU failed; delete it by hand" >&2
  rm -f "$LOG" "${RAW:-}"
}
trap cleanup EXIT

# Suite imageperf (measurement only): large test images reach the device through the gallery
# (`upload-media`), which the debug build reads with READ_MEDIA_IMAGES.
if [ "$SUITE" = imageperf ]; then
  : "${PIDROID_IMAGEPERF_DIR:?set PIDROID_IMAGEPERF_DIR to a directory of .jpg/.png images}"
  for f in "$PIDROID_IMAGEPERF_DIR"/*.jpg "$PIDROID_IMAGEPERF_DIR"/*.png; do
    [ -f "$f" ] && "$RC" android upload-media "$EMU" "$f" >&2
  done
  "$RC" android permissions grant "$EMU" photos --app "$PACKAGE" >&2
fi

# Before the first launch, for every suite (C4, C12): MainActivity asks for POST_NOTIFICATIONS
# while it is not granted, and that dialog must not cover the run; the `notify` suite posts.
"$RC" android permissions grant "$EMU" notifications --app "$PACKAGE" >&2

# run.cloud sometimes answers launch-app with "API 501 ... does not support app launch yet"
# right after create; try 4 times, 12 s apart, and fail after the last. Only that 501 is
# downgraded to a warning, and only for suites a deep link starts (not `ui` or
# `--after-terminate`, which need the launcher start): the deep link starts the app itself
# (seen on every session on 2026-11-27). Any other launch failure stays fatal.
launch() {
  local i out
  for i in 1 2 3 4; do
    if out="$("$RC" android launch-app "$EMU" "$PACKAGE" 2>&1)"; then
      echo "$out" >&2
      return 0
    fi
    echo "$out" >&2
    if [ "$i" -lt 4 ]; then
      echo "launch-app failed (attempt $i of 4); retrying in 12 s" >&2
      sleep 12
    fi
  done
  if [ "$SUITE" != ui ] && [ -z "$AFTER_TERMINATE" ] && grep -q 'API 501' <<<"$out"; then
    echo "WARNING: launch-app answered API 501 4 times; the deep link starts the app" >&2
    return 0
  fi
  echo "FAIL: launch-app failed 4 times" >&2
  exit 1
}

# The `ui` suite starts its tests at the launch: follow the log from before it. Follow mode
# writes one JSON object per log entry to $RAW; the filter below turns the PidroidTest entries
# into plain lines in $LOG, printed as they arrive, until SELFTEST DONE.
RAW="$(mktemp)"
"$RC" android logs "$EMU" -f --json >"$RAW" 2>&1 &
LOGS_PID=$!

launch
# After the launch retries: the timeouts count from the launch that worked.
LAUNCHED=$SECONDS
if [ "$SUITE" != ui ]; then
  # Let the process start (the core init and the mock) before the deep link.
  sleep 5
  if [ -n "$AFTER_TERMINATE" ]; then
    echo "== terminate and launch again ==" >&2
    "$RC" android terminate-app "$EMU" "$PACKAGE" >&2
    sleep 2
    launch
    sleep 5
  fi
  "$RC" android open-url --id "$EMU" "pidroid-debug://selftest/$SUITE" >&2
fi

echo "== follow logcat (PidroidTest) ==" >&2
FILTER='
  const lines = require("fs").readFileSync(process.argv[1], "utf8").split("\n");
  for (const line of lines) {
    let e;
    try { e = JSON.parse(line); } catch { continue; }
    const tag = e.tag ?? e.logTag ?? "";
    const msg = e.message ?? e.msg ?? e.text ?? e.line ?? "";
    const text = typeof msg === "string" ? msg : JSON.stringify(msg);
    // Logcat threadtime text ("<date> <time> <pid> <tid> I PidroidTest: <line>") or a tagged
    // entry; either way print only <line>.
    // The UI test logs through Dart, tag `flutter` (C15).
    const m = /\sPidroidTest\s*: (.*)$/.exec(text) ?? /flutter\s*: PidroidTest (.*)$/.exec(text);
    if (m) console.log(m[1]);
    else if (tag === "PidroidTest") console.log(text);
    else if (tag === "flutter" && text.startsWith("PidroidTest ")) console.log(text.slice(12));
    // Sizes, times and peak RSS from the isolated converter (suites html and images, tag
    // PidroidConvert), as CONVERT <line>.
    else if (tag === "PidroidConvert" || /\sPidroidConvert\s*: /.test(text)) console.log("CONVERT " + text.replace(/^.*PidroidConvert\s*: /, ""));
    // A crash of the app: the Java runtime ("FATAL EXCEPTION" then "Process: <pkg>, PID: n")
    // or a native fatal signal ("Fatal signal ... (<pkg>)", debuggerd ">>> <pkg> <<<").
    else if (/Process: app\.pidroid\.debug, PID/.test(text) ||
             /Fatal signal .*\(app\.pidroid\.debug\)/.test(text) ||
             />>> app\.pidroid\.debug <<</.test(text)) console.log("CRASH " + text.trim());
    // (After the app crash check.) The isolated converter process (`<pkg>:convert`) dying or failing, which the tests expect
    // for hostile input: its fatal signal, Java crash or SELinux denials, and the platform image
    // decoder messages (as CONVERT-PROC <line>; never a failure of the run).
    else if (/app\.pidroid\.debug:convert/.test(text) || /isolated_app/.test(text) ||
             ["AndroidRuntime", "HeifDecoderImpl", "ImageDecoder", "AvifDecoder", "CrabbyAvif"].includes(tag)) console.log("CONVERT-PROC " + (tag ? tag + ": " : "") + text.trim());
  }'
PRINTED=0
STREAM_ENDED=
while :; do
  node -e "$FILTER" "$RAW" >"$LOG"
  tail -n +$((PRINTED + 1)) "$LOG"
  PRINTED=$(wc -l <"$LOG")
  grep -q 'SELFTEST DONE' "$LOG" && break
  if grep -q '^CRASH ' "$LOG"; then
    sleep 3 # the rest of the crash report
    node -e "$FILTER" "$RAW" >"$LOG"
    tail -n +$((PRINTED + 1)) "$LOG"
    echo "FAILED: $PACKAGE crashed" >&2
    kill "$LOGS_PID" 2>/dev/null || true
    exit 1
  fi
  if ! kill -0 "$LOGS_PID" 2>/dev/null; then
    STREAM_ENDED=1
    break
  fi
  # The follower does not notice a session that ended (say an idle timeout): ask every 30 s.
  if [ $((SECONDS % 30)) -lt 5 ] && "$RC" android get "$EMU" --json | node -e '
      const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
      process.exit(j.releasedAt ? 0 : 1);'; then
    echo "FAILED: the emulator session ended" >&2
    STREAM_ENDED=1
    break
  fi
  [ $((SECONDS - LAUNCHED)) -ge "$TIMEOUT_S" ] && break
  if [ "$SUITE" = ui ] && [ "$PRINTED" -eq 0 ] && [ $((SECONDS - LAUNCHED)) -ge 90 ]; then
    # The integration_test binding ran nothing without a test driver.
    echo "FAILED: no PidroidTest line within 90 s of the launch" >&2
    break
  fi
  sleep 5
done
kill "$LOGS_PID" 2>/dev/null || true
wait "$LOGS_PID" 2>/dev/null || true

if [ -n "$AFTER_TERMINATE" ]; then
  echo "== the exit record after terminate-app ==" >&2
  grep '^last exit:' "$LOG" | head -1 >&2 || echo "no last exit: line" >&2
fi
DONE="$(grep -o 'SELFTEST DONE passed=[0-9]* failed=[0-9]* expected=[0-9]*' "$LOG" | tail -1 || true)"
if [ -z "$DONE" ]; then
  if [ -n "$STREAM_ENDED" ]; then
    echo "FAILED: the log stream ended without SELFTEST DONE; its last lines:" >&2
    tail -n 20 "$RAW" >&2
  else
    echo "FAILED: no SELFTEST DONE within $TIMEOUT_S s of the launch" >&2
  fi
  exit 1
fi
if grep -q '^FAIL ' "$LOG" || ! echo "$DONE" | grep -q 'failed=0 '; then
  echo "FAILED: $DONE" >&2
  exit 1
fi
read -r PASSED FAILED EXPECTED < <(echo "$DONE" | sed 's/.*passed=\([0-9]*\) failed=\([0-9]*\) expected=\([0-9]*\)/\1 \2 \3/')
if [ $((PASSED + FAILED)) -ne "$EXPECTED" ]; then
  echo "FAILED: $DONE: passed + failed is not the expected $EXPECTED tests" >&2
  exit 1
fi
echo "$DONE" >&2
