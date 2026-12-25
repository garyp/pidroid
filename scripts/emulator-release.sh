#!/usr/bin/env bash
# The signed-release rehearsal on run.cloud emulators (W2; Phase 4b Task 1, preflight F1, G15, G17).
#
#   scripts/emulator-release.sh                    # the release APK, signed with a throwaway key: install, launch, Home
#   scripts/emulator-release.sh --update           # also the update test (below)
#   scripts/emulator-release.sh --verify <session> debug|release
#                                                  # after a hand over-install: check that session
#
# Throwaway keys only (G15): each run makes RSA 4096 keys with keytool in a `mktemp -d` that the
# EXIT trap removes, and builds `app.pidroid` signed with them for the emulator alone. Never install
# such an APK on a phone: a later APK signed with the real key cannot update it.
#
# Plain run: builds the x86_64 release APK (versionCode 20000) signed with key A, pushes it with
# `runcloud asset push`, creates an emulator with it installed, launches `app.pidroid` and waits
# for the accessibility node `Home`.
#
# --update: run.cloud has no install command, so an update is `android delete --save-state --wait`,
# then `android create --restore-state <state> --install-asset <next>` (F1). First the debug pair,
# whose read-back is the only evidence that this path keeps the app and its data: debug n
# (20000), self-test suite `update_seed` (`mockSeedConversation`: a conversation `update-check`, a
# sealed secret, a grant), then debug n+1 (20001) over it and suite `update_check` (all three read
# back, no refusal). Then the release pair: n (20000, key A), Home; n+1 (20001, key A) over it,
# Home. Last the control (a failed install ends the session): an APK of the same id signed with
# key B over n+1 must be refused, which proves n+1 went over n and not onto a fresh device. The
# release n is also checked with scripts/release-check.sh (key A's fingerprint as the expected
# certificate).
#
# If a restore keeps nothing (`--restore-state` falls back to a clean device) or an install over
# it fails, the script stops and prints the session and asset ids: install the asset over that
# session by hand (the run.cloud MCP `install_app` tool; AGENTS.md allows it for installs), then
# run `--verify <session> debug|release`. Record which path worked in the rulings file (F1).
#
# Every failure exits non-zero; every emulator this run creates is deleted on exit (except one the
# script stops on for a hand install, which it names). Needs ANDROID_HOME, ANDROID_NDK_HOME,
# Flutter (ui/android/README.md), keytool, and RUN_CLOUD_API_KEY (a Claude cloud session's proxy
# injects the real key; a dummy is set, AGENTS.md).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$ROOT/scripts/android-env.sh"
RUNCLOUD_VERSION=0.2.232
RUNCLOUD_DIR="${RUNCLOUD_DIR:-$HOME/.cache/pidroid-runcloud}"
RELEASE_PKG=app.pidroid
DEBUG_PKG=app.pidroid.debug

MODE=plain
VERIFY_SESSION=
VERIFY_KIND=
case "${1:-}" in
  "") ;;
  --update) MODE=update ;;
  --verify)
    MODE=verify
    VERIFY_SESSION="${2:?--verify needs a session id}"
    VERIFY_KIND="${3:?--verify needs debug or release}"
    case "$VERIFY_KIND" in debug | release) ;; *) echo "--verify: debug or release" >&2; exit 2 ;; esac ;;
  *) echo "usage: $0 [--update | --verify <session> debug|release]" >&2; exit 2 ;;
esac

if [ -f /root/.ccr/ca-bundle.crt ]; then
  # A Claude cloud session: Node's fetch must use the proxy, which holds the real key.
  export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt
  export RUN_CLOUD_API_KEY="${RUN_CLOUD_API_KEY:-rc_dummy}"
fi
# The CLI's JSON is read with its stderr, so a Node warning (the proxy support is experimental) would break the parse.
export NODE_NO_WARNINGS=1
: "${RUN_CLOUD_API_KEY:?set RUN_CLOUD_API_KEY}"
RC="$RUNCLOUD_DIR/node_modules/.bin/runcloud"
if [ ! -x "$RC" ]; then
  mkdir -p "$RUNCLOUD_DIR"
  npm i --prefix "$RUNCLOUD_DIR" "runcloud@$RUNCLOUD_VERSION" >&2
fi

WORK="$(mktemp -d)"
SESSIONS=()
KEEP_SESSION=
cleanup() {
  local s
  for s in "${SESSIONS[@]}"; do
    [ "$s" = "$KEEP_SESSION" ] && continue
    "$RC" android delete "$s" >/dev/null 2>&1 || true
  done
  # The keys and their passwords live only here.
  rm -rf "$WORK"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

json_field() { # $1: JS expression on `j`; stdin: JSON
  node -e '
    const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
    const v = eval(process.argv[1]);
    if (v === undefined || v === null || v === "") process.exit(1);
    console.log(v);' "$1"
}

# --- the emulator helpers ---

# Creates an emulator (extra `create` arguments in $@) and records it for cleanup; its id is in
# $EMU. Not called in a command substitution: the record must reach the EXIT trap.
create() {
  local out
  EMU=
  out="$("$RC" android create --hard-timeout 30m --inactivity-timeout 10m --json "$@" 2>&1)" || {
    echo "$out" >&2
    return 1
  }
  EMU="$(json_field 'j.id ?? j.sessionId ?? j.session?.id' <<<"$out")" || {
    echo "no session id in: $out" >&2
    return 1
  }
  SESSIONS+=("$EMU")
}

# Ends session $1 saving its apps and data; prints the state id.
save_state() {
  local out
  out="$("$RC" android delete "$1" --save-state --wait --json 2>&1)" || {
    echo "$out" >&2
    return 1
  }
  json_field 'j.stateId ?? j.state?.id ?? j.savedState?.id ?? j.id' <<<"$out" || {
    echo "no state id in: $out" >&2
    return 1
  }
}

# The center of the (last) accessibility node labelled $2 (any case) on session $1, as "x y".
find_node() {
  "$RC" android accessibility-tree "$1" --json 2>/dev/null | node -e '
    const label = process.argv[1].toLowerCase();
    let tree;
    try { tree = JSON.parse(require("fs").readFileSync(0, "utf8")); } catch { process.exit(1); }
    const texts = (n) => [n.label, n.value, n.native?.contentDescription, n.native?.text]
      .filter((t) => typeof t === "string").map((t) => t.trim().toLowerCase());
    const found = [];
    const walk = (n) => { if (texts(n).includes(label)) found.push(n); (n.children ?? []).forEach(walk); };
    (tree.roots ?? []).forEach(walk);
    const n = found.filter((n) => n.bounds?.width > 0).pop();
    if (!n) process.exit(1);
    const { width, height } = tree.screen;
    console.log(((n.bounds.x + n.bounds.width / 2) / width).toFixed(4), ((n.bounds.y + n.bounds.height / 2) / height).toFixed(4));
  ' "$2"
}

# Waits up to $3 s (default 60) for node $2 on session $1.
expect_node() {
  local i
  for i in $(seq 1 $(( ${3:-60} / 3 ))); do
    find_node "$1" "$2" >/dev/null && return 0
    sleep 3
  done
  echo "no node \"$2\" within ${3:-60} s; the screen shows:" >&2
  "$RC" android accessibility-tree "$1" 2>/dev/null | grep -v '^ *\(group\|other\) @' | head -40 >&2 || true
  return 1
}

# Starts package $2 on session $1: `launch-app`, retried (run.cloud sometimes answers 501 right
# after create). The release manifest refuses an intent with no action (enforceIntentFilter
# alone), which `launch-app` may send; then the app is started as a user would, from the
# launcher's app list (its label $3).
launch() {
  local i
  for i in 1 2 3 4; do
    "$RC" android launch-app "$1" "$2" >&2 && sleep 5 && return 0
    sleep 12
  done
  echo "launch-app failed; starting $3 from the launcher" >&2
  "$RC" android press-button "$1" home >/dev/null
  sleep 2
  "$RC" android swipe "$1" 0.5 0.9 0.5 0.2 >/dev/null
  sleep 2
  local xy
  xy="$(find_node "$1" "$3")" || { echo "no launcher icon \"$3\"" >&2; return 1; }
  # shellcheck disable=SC2086
  "$RC" android tap "$1" $xy >/dev/null
  sleep 5
}

# Launches the release app on session $1 and waits for Home; from the launcher if launch-app
# did not bring it up.
release_home() {
  "$RC" android permissions grant "$1" notifications --app "$RELEASE_PKG" >&2 || true
  launch "$1" "$RELEASE_PKG" PiDroid || return 1
  if ! expect_node "$1" Home 45; then
    echo "Home did not show after launch-app; trying the launcher" >&2
    "$RC" android press-button "$1" home >/dev/null
    sleep 2
    "$RC" android swipe "$1" 0.5 0.9 0.5 0.2 >/dev/null
    sleep 2
    local xy
    xy="$(find_node "$1" PiDroid)" || { echo "no launcher icon PiDroid" >&2; return 1; }
    # shellcheck disable=SC2086
    "$RC" android tap "$1" $xy >/dev/null
    expect_node "$1" Home 60 || return 1
  fi
  echo "Home shows on $1"
}

# Runs debug self-test suite $2 on session $1 (the app already launched): opens
# pidroid-debug://selftest/$2 and follows logcat until its SELFTEST DONE line; fails unless
# every test passed and none was lost.
run_suite() {
  local emu="$1" suite="$2" raw="$WORK/logs-$2.jsonl" lines="$WORK/lines-$2.txt" pid start done_line
  : >"$raw"
  "$RC" android logs "$emu" -f --json >>"$raw" 2>/dev/null &
  pid=$!
  sleep 2
  "$RC" android open-url --id "$emu" "pidroid-debug://selftest/$suite" >&2
  start=$SECONDS
  while :; do
    node -e '
      for (const line of require("fs").readFileSync(process.argv[1], "utf8").split("\n")) {
        let e;
        try { e = JSON.parse(line); } catch { continue; }
        const msg = e.message ?? e.msg ?? e.text ?? e.line ?? "";
        const text = typeof msg === "string" ? msg : JSON.stringify(msg);
        const m = /\sPidroidTest\s*: (.*)$/.exec(text);
        if (m) console.log(m[1]);
        else if ((e.tag ?? e.logTag) === "PidroidTest") console.log(text);
        else if (/Process: app\.pidroid\.debug, PID|Fatal signal .*\(app\.pidroid\.debug\)/.test(text)) console.log("CRASH " + text.trim());
      }' "$raw" | awk '!seen[$0]++' >"$lines"
    done_line="$(grep -o 'SELFTEST DONE passed=[0-9]* failed=[0-9]* expected=[0-9]*' "$lines" | tail -1 || true)"
    [ -n "$done_line" ] && break
    grep -q '^CRASH ' "$lines" && break
    [ $((SECONDS - start)) -ge 300 ] && break
    if ! kill -0 "$pid" 2>/dev/null; then
      # The follower ended (seen in emulator-selftest.sh): catch up, follow again.
      "$RC" android logs "$emu" --tail 1000 --json 2>/dev/null | node -e '
        const s = require("fs").readFileSync(0, "utf8");
        let j; try { j = JSON.parse(s); } catch { process.exit(0); }
        const list = Array.isArray(j) ? j : Object.values(j ?? {}).find((v) => Array.isArray(v)) ?? [j];
        for (const e of list) console.log(JSON.stringify(e));' >>"$raw" || true
      "$RC" android logs "$emu" -f --json >>"$raw" 2>/dev/null &
      pid=$!
    fi
    sleep 3
  done
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  sed "s/^/  [$suite] /" "$lines" >&2
  [ -n "$done_line" ] || { echo "suite $suite: no SELFTEST DONE within 300 s" >&2; return 1; }
  local passed failed expected
  read -r passed failed expected < <(sed 's/.*passed=\([0-9]*\) failed=\([0-9]*\) expected=\([0-9]*\)/\1 \2 \3/' <<<"$done_line")
  if [ "$failed" != 0 ] || [ "$passed" != "$expected" ] || [ "$expected" = 0 ]; then
    echo "suite $suite: $done_line" >&2
    return 1
  fi
  echo "suite $suite: $done_line"
}

# Runs debug suite $2 on a fresh launch of the debug app on session $1.
debug_suite() {
  "$RC" android permissions grant "$1" notifications --app "$DEBUG_PKG" >&2 || true
  # The debug manifest allows the null action launch-app sends (allowNullAction); the deep link
  # starts the app on its own when launch-app answers 501.
  launch "$1" "$DEBUG_PKG" "PiDroid debug" || true
  sleep 5
  run_suite "$1" "$2"
}

# Stops for a hand install (F1): prints the ids and keeps session $1.
stop_for_hand_install() { # $1 session, $2 asset, $3 kind, $4 why
  KEEP_SESSION="$1"
  cat >&2 <<EOF
STOPPED: $4
  The update path through --save-state/--restore-state did not hold (F1). Session $1 is kept.
  Install asset $2 over it with the run.cloud MCP install_app tool (AGENTS.md allows it for
  installs), then run:   scripts/emulator-release.sh --verify $1 $3
  and record which path worked in the rulings file. Delete the session afterwards.
EOF
  exit 1
}

if [ "$MODE" = verify ]; then
  SESSIONS=()
  if [ "$VERIFY_KIND" = debug ]; then
    debug_suite "$VERIFY_SESSION" update_check || fail "update_check on $VERIFY_SESSION"
  else
    release_home "$VERIFY_SESSION" || fail "no Home on $VERIFY_SESSION"
  fi
  echo "== verified $VERIFY_SESSION ($VERIFY_KIND); delete it with: runcloud android delete $VERIFY_SESSION =="
  exit 0
fi

# --- keys (G15: throwaway, emulator only) ---
echo "== throwaway keys (RSA 4096, in a temp dir removed on exit) ==" >&2
command -v keytool >/dev/null || fail "keytool is missing (a JDK)"
make_key() { # $1: name; prints nothing; writes $WORK/$1.p12 and $WORK/$1.pass
  head -c 24 /dev/urandom | base64 | tr -d '/+=' >"$WORK/$1.pass"
  keytool -genkeypair -keyalg RSA -keysize 4096 -validity 3650 -alias "$1" \
    -dname "CN=PiDroid throwaway rehearsal key $1 (emulator only)" \
    -storetype PKCS12 -keystore "$WORK/$1.p12" \
    -storepass:file "$WORK/$1.pass" -keypass:file "$WORK/$1.pass" >/dev/null 2>&1 ||
    fail "keytool could not make key $1"
}
make_key rehearsal-a
[ "$MODE" = update ] && make_key rehearsal-b
fingerprint() {
  keytool -list -v -keystore "$WORK/$1.p12" -storetype PKCS12 -storepass:file "$WORK/$1.pass" -alias "$1" 2>/dev/null |
    sed -n 's/^[[:space:]]*SHA256: //p' | tr -d ':' | tr 'A-F' 'a-f'
}
FP_A="$(fingerprint rehearsal-a)"
[ -n "$FP_A" ] || fail "no fingerprint for key A"
echo "key A certificate SHA-256: $FP_A" >&2

# --- builds ---
command -v flutter >/dev/null || fail "flutter is not on PATH: run `mise install`, then this script through `mise exec --`"
: "${ANDROID_HOME:?set ANDROID_HOME}" "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
(cd "$ROOT/ui" && flutter pub get >&2)
# The release build compiles GeneratedPluginRegistrant without the dev-only plugins (test.sh).
(cd "$ROOT/ui" && flutter build apk --release --config-only >&2)
OUT="$ROOT/ui/android/app/build/outputs/apk"
gradle() { (cd "$ROOT/ui/android" && ./gradlew -q -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 "$@") >&2; }
# A signed release build of versionCode $2 with key $1, copied to $WORK/$3.
build_release() {
  rm -rf "$OUT/release"
  PIDROID_KEYSTORE="$WORK/$1.p12" PIDROID_KEYSTORE_PASSWORD="$(cat "$WORK/$1.pass")" \
    PIDROID_KEY_ALIAS="$1" PIDROID_KEY_PASSWORD="$(cat "$WORK/$1.pass")" \
    gradle "-Ppidroid.versionCode=$2" :app:assembleRelease
  [ -s "$OUT/release/app-release.apk" ] || fail "the signed release build gave no app-release.apk"
  [ ! -e "$OUT/release/app-release-unsigned.apk" ] || fail "the signed release build also left app-release-unsigned.apk"
  cp "$OUT/release/app-release.apk" "$WORK/$3"
  rm -rf "$OUT/release"
}
build_debug() { # $1 versionCode, $2 name
  gradle "-Ppidroid.versionCode=$1" :app:assembleDebug
  cp "$OUT/debug/app-debug.apk" "$WORK/$2"
}
echo "== build the release APK n (20000, key A) ==" >&2
build_release rehearsal-a 20000 release-n.apk
if [ "$MODE" = update ]; then
  echo "== build the release APKs n+1 (20001, key A) and the control (20002, key B) ==" >&2
  build_release rehearsal-a 20001 release-n1.apk
  build_release rehearsal-b 20002 release-control.apk
  echo "== build the debug APKs n (20000) and n+1 (20001) ==" >&2
  build_debug 20001 debug-n1.apk
  build_debug 20000 debug-n.apk
  echo "== release-check on the signed release n ==" >&2
  # Key A is not the release key, so release-check runs from a copy whose committed fingerprint is
  # key A's (the files it reads beside itself are copied too).
  mkdir -p "$WORK/check/scripts" "$WORK/check/ui/android/gradle" "$WORK/check/docs/release"
  cp "$ROOT/docs/release/known-limits.md" "$WORK/check/docs/release/"
  cp "$ROOT/scripts/android-env.sh" "$ROOT/scripts/base-archive.mjs" "$WORK/check/scripts/"
  cp "$ROOT/ui/android/gradle/libs.versions.toml" "$WORK/check/ui/android/gradle/"
  sed "s/^RELEASE_CERT_SHA256=\".*\"\$/RELEASE_CERT_SHA256=\"$FP_A\"/" "$ROOT/scripts/release-check.sh" >"$WORK/check/scripts/release-check.sh"
  grep -q "^RELEASE_CERT_SHA256=\"$FP_A\"\$" "$WORK/check/scripts/release-check.sh" || fail "could not set key A's fingerprint in the release-check copy"
  PIDROID_RELEASE_CERT_SHA256="$FP_A" bash "$WORK/check/scripts/release-check.sh" --abi x86_64 "$WORK/release-n.apk" >&2
fi

push() { # $1 file, $2 name; prints the asset id
  "$RC" asset push --name "$2" --json "$1" | json_field 'j.id ?? j.assetId ?? j.asset?.id'
}

# --- the debug pair (--update) ---
if [ "$MODE" = update ]; then
  echo "== the debug pair: n, update_seed; n+1 over it, update_check ==" >&2
  A_DN="$(push "$WORK/debug-n.apk" pidroid-update-debug-n)"
  A_DN1="$(push "$WORK/debug-n1.apk" pidroid-update-debug-n1)"
  create --install-asset "$A_DN" || fail "create with the debug n"
  echo "debug n on $EMU" >&2
  debug_suite "$EMU" update_seed || fail "update_seed on the debug n"
  STATE="$(save_state "$EMU")" || fail "delete --save-state of $EMU"
  echo "saved state $STATE" >&2
  create --restore-state "$STATE" --install-asset "$A_DN1" ||
    fail "create --restore-state $STATE --install-asset $A_DN1 failed (the install over n); re-run after a hand install (see --verify)"
  echo "debug n+1 over n on $EMU" >&2
  debug_suite "$EMU" update_check || stop_for_hand_install "$EMU" "$A_DN1" debug \
    "update_check failed on $EMU: the restore kept nothing, or n+1 did not go over n"
  echo "DEBUG PAIR PASSED: the restore-state path keeps the app and its data" >&2
  "$RC" android delete "$EMU" >/dev/null
fi

# --- the release n (and pair) ---
echo "== the release n: install, launch, Home ==" >&2
A_RN="$(push "$WORK/release-n.apk" pidroid-release-n)"
create --install-asset "$A_RN" || fail "create with the release n ($A_RN)"
echo "release n on $EMU" >&2
release_home "$EMU" || fail "the release n shows no Home on $EMU"
if [ "$MODE" = plain ]; then
  "$RC" android delete "$EMU" >/dev/null
  echo "== RELEASE RUN PASSED =="
  exit 0
fi

echo "== the release n+1 over n ==" >&2
A_RN1="$(push "$WORK/release-n1.apk" pidroid-release-n1)"
STATE="$(save_state "$EMU")" || fail "delete --save-state of $EMU"
create --restore-state "$STATE" --install-asset "$A_RN1" ||
  fail "create --restore-state $STATE --install-asset $A_RN1 failed (the release install over n)"
echo "release n+1 over n on $EMU" >&2
release_home "$EMU" || stop_for_hand_install "$EMU" "$A_RN1" release "the release n+1 shows no Home on $EMU"

echo "== the control: key B over n+1 must be refused ==" >&2
A_RC="$(push "$WORK/release-control.apk" pidroid-release-control)"
STATE="$(save_state "$EMU")" || fail "delete --save-state of $EMU"
if create --restore-state "$STATE" --install-asset "$A_RC" 2>"$WORK/control.err"; then
  cat "$WORK/control.err" >&2
  fail "the APK signed with key B installed over n+1 on $EMU: the restore did not keep n+1 (a clean device), so the pair proves nothing"
fi
echo "refused, as expected: $(tr '\n' ' ' <"$WORK/control.err" | cut -c1-400)" >&2
# run.cloud reports any failed install as a generic 502 (AGENTS.md), so show that the key-B APK
# itself installs on a clean device: the refusal above is then the signature mismatch.
create --install-asset "$A_RC" ||
  fail "the key-B APK does not install on a clean device either: the refusal above proves nothing"
echo "the key-B APK installs on a clean device ($EMU): the refusal was the certificate" >&2
"$RC" android delete "$EMU" >/dev/null
echo "== UPDATE RUN PASSED: debug pair read back, release n+1 over n, key B refused =="
