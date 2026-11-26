#!/usr/bin/env bash
# Runs the debug APK's in-app self-tests on a run.cloud Android emulator.
#
#   scripts/emulator-selftest.sh <suite>        # `all` or a suite name, e.g. `core`
#
# Builds the debug APK for x86_64, pushes it with `runcloud asset push`, creates an emulator
# with it installed, launches the app, opens pidroid-debug://selftest/<suite>, follows logcat
# until `SELFTEST DONE` (printing the `PidroidTest` lines), then deletes the emulator.
# Exits non-zero on any FAIL, on a missing DONE line, or after 25 minutes.
#
# The runcloud CLI (pinned) is installed into $RUNCLOUD_DIR (default ~/.cache/pidroid-runcloud).
# Needs ANDROID_HOME (and the toolchain in android/README.md) and RUN_CLOUD_API_KEY; in a
# Claude cloud session the proxy injects the real key, so a dummy one is set (CLAUDE.md).
set -euo pipefail

if [ $# -ne 1 ]; then
  echo "usage: $0 <suite>" >&2
  exit 2
fi
SUITE="$1"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUNCLOUD_VERSION=0.2.232
RUNCLOUD_DIR="${RUNCLOUD_DIR:-$HOME/.cache/pidroid-runcloud}"
TIMEOUT_S=$((25 * 60)) # from the script's start ($SECONDS)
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

echo "== build the debug APK (x86_64) ==" >&2
(cd "$ROOT/android" && ./gradlew -q -Ppidroid.abis=x86_64 :app:assembleDebug)
APK="$ROOT/android/app/build/outputs/apk/debug/app-debug.apk"

echo "== push $APK ==" >&2
ASSET="$("$RC" asset push --name pidroid-debug --json "$APK" | node -e '
  const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
  const id = j.id ?? j.assetId ?? j.asset?.id;
  if (!id) { console.error("no asset id in " + JSON.stringify(j)); process.exit(1); }
  console.log(id);')"
echo "asset $ASSET" >&2

echo "== create the emulator ==" >&2
EMU="$("$RC" android create --install-asset "$ASSET" --hard-timeout 30m --json | node -e '
  const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
  const id = j.id ?? j.sessionId ?? j.session?.id;
  if (!id) { console.error("no session id in " + JSON.stringify(j)); process.exit(1); }
  console.log(id);')"
echo "emulator $EMU" >&2
LOG="$(mktemp)"
cleanup() {
  echo "== delete the emulator $EMU ==" >&2
  "$RC" android delete "$EMU" >&2 || echo "WARNING: delete $EMU failed; delete it by hand" >&2
  rm -f "$LOG" "${RAW:-}"
}
trap cleanup EXIT

"$RC" android launch-app "$EMU" "$PACKAGE" >&2
# Let the process start (the core init and the mock) before the deep link.
sleep 5
"$RC" android open-url --id "$EMU" "pidroid-debug://selftest/$SUITE" >&2

echo "== follow logcat (PidroidTest) ==" >&2
# Follow mode writes one JSON object per log entry to $RAW; the filter turns the PidroidTest
# entries into plain lines in $LOG, printed as they arrive, until SELFTEST DONE.
RAW="$(mktemp)"
"$RC" android logs "$EMU" -f --json >"$RAW" 2>&1 &
LOGS_PID=$!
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
    const m = /\sPidroidTest\s*: (.*)$/.exec(text);
    if (m) console.log(m[1]);
    else if (tag === "PidroidTest") console.log(text);
  }'
PRINTED=0
STREAM_ENDED=
while :; do
  node -e "$FILTER" "$RAW" >"$LOG"
  tail -n +$((PRINTED + 1)) "$LOG"
  PRINTED=$(wc -l <"$LOG")
  grep -q 'SELFTEST DONE' "$LOG" && break
  if ! kill -0 "$LOGS_PID" 2>/dev/null; then
    STREAM_ENDED=1
    break
  fi
  [ "$SECONDS" -ge "$TIMEOUT_S" ] && break
  sleep 5
done
kill "$LOGS_PID" 2>/dev/null || true
wait "$LOGS_PID" 2>/dev/null || true

DONE="$(grep -o 'SELFTEST DONE passed=[0-9]* failed=[0-9]*' "$LOG" | tail -1 || true)"
if [ -z "$DONE" ]; then
  if [ -n "$STREAM_ENDED" ]; then
    echo "FAILED: the log stream ended without SELFTEST DONE; its last lines:" >&2
    tail -n 20 "$RAW" >&2
  else
    echo "FAILED: no SELFTEST DONE within $TIMEOUT_S s" >&2
  fi
  exit 1
fi
if grep -q '^FAIL ' "$LOG" || ! echo "$DONE" | grep -q 'failed=0$'; then
  echo "FAILED: $DONE" >&2
  exit 1
fi
echo "$DONE" >&2
