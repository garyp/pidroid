#!/usr/bin/env bash
# The upgrade test from the last release, on run.cloud emulators (docs/release/checklist.md).
#
#   scripts/emulator-release.sh [--update] [--from <version>]  # the test (below)
#   scripts/emulator-release.sh --save <version>               # keep that release's APKs for later tests
#   scripts/emulator-release.sh --verify <session> debug|release
#                                                              # after a hand over-install: check that session
#
# The old builds are the last release's (the highest `v*` tag older than this checkout's versionName,
# or --from, which must be older too): its x86_64 debug APK and unsigned release APK, saved under
# $PIDROID_RELEASE_APKS/<version>/ (default /mnt/project-files/release-apks/, or
# ~/.cache/pidroid-release-apks/ without that folder). A set that is missing, damaged or built from
# other code than the tag is built from the tag and saved. The new builds are this checkout's: the
# same two APKs, which Gradle reuses from a `scripts/test.sh` run as far as they are up to date.
# The new versionName is always above the old one, so that What's new, which opens once per
# versionName that arrives by an update, shows that the new release went over the old. A checkout
# that has moved on from a tag of its own versionName is refused: bump versionName first.
#
# All four are re-signed with one throwaway key, made with keytool in a `mktemp -d` that the EXIT
# trap removes. Never install such an `app.pidroid` on a phone: an APK signed with the real key
# cannot update it (G15).
#
# run.cloud has no install command, so an update is `android delete --save-state --wait`, then
# `android create --restore-state <state> --install-asset <next>` (F1). The test:
#   1. old debug, self-test suite `update_seed` (`mockSeedConversation`: a conversation
#      `update-check`, a sealed secret, a grant); new debug over it, suite `update_check` (all three
#      read back, no refusal). This also shows that the update path keeps the app and its data.
#   2. old release, Home; new release over it, What's new, then Home.
#   3. new release on a clean device, Home.
# The new release is also checked with scripts/release-check.sh (the throwaway key's fingerprint as
# the expected certificate).
#
# If a restore keeps nothing (`--restore-state` falls back to a clean device) or an install over
# it fails, the script stops and prints the session and asset ids: install the asset over that
# session by hand (the run.cloud MCP `install_app` tool; AGENTS.md allows it for installs), then
# run `--verify <session> debug|release`. That checks the one step that stopped; the steps after it
# have not run, so the test has not passed. Record which path worked in the rulings file (F1).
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

# What an APK is built from (code, bundled documents, toolchain pins): a saved set holds while none
# of this differs from its tag.
CODE=(core runtime-js ui scripts/build-android-libs.sh scripts/android-env.sh scripts/gen-notices.mjs scripts/notices LICENSE
  docs/CHANGELOG.md docs/release/known-limits.md rust-toolchain.toml mise.toml mise.lock)
if [ -n "${PIDROID_RELEASE_APKS:-}" ]; then
  APKS="$PIDROID_RELEASE_APKS"
elif [ -d /mnt/project-files/ ]; then
  APKS=/mnt/project-files/release-apks
else
  APKS="$HOME/.cache/pidroid-release-apks"
fi

usage() {
  echo "usage: $0 [--update] [--from <version>] | --save <version> | --verify <session> debug|release" >&2
  exit 2
}
MODE=update
FROM=
SAVE=
VERIFY_SESSION=
VERIFY_KIND=
while [ $# -gt 0 ]; do
  case "$1" in
    --update) shift ;;
    --from) FROM="${2:?--from needs a version}"; shift 2 ;;
    --save) MODE=save; SAVE="${2:?--save needs a version}"; shift 2 ;;
    --verify)
      MODE=verify
      VERIFY_SESSION="${2:?--verify needs a session id}"
      VERIFY_KIND="${3:?--verify needs debug or release}"
      case "$VERIFY_KIND" in debug | release) ;; *) usage ;; esac
      shift 3 ;;
    *) usage ;;
  esac
done

if [ -f /root/.ccr/ca-bundle.crt ]; then
  # A Claude cloud session: Node's fetch must use the proxy, which holds the real key.
  export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt
  export RUN_CLOUD_API_KEY="${RUN_CLOUD_API_KEY:-rc_dummy}"
fi
# The CLI's JSON is read with its stderr, so a Node warning (the proxy support is experimental) would break the parse.
export NODE_NO_WARNINGS=1
: "${RUN_CLOUD_API_KEY:?set RUN_CLOUD_API_KEY}"
RC="$RUNCLOUD_DIR/node_modules/.bin/runcloud"
if [ "$MODE" != save ] && [ ! -x "$RC" ]; then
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
  if [ -d "$WORK/src" ]; then
    git -C "$ROOT" worktree remove --force "$WORK/src" >/dev/null 2>&1 || true
  fi
  # The key and its password live only here.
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

# Waits up to $2 s for the release app on session $1 to show Home, going Back from What's new when
# that opens. With $3 = whats-new, only the Home after What's new counts: the app opens the page
# over a Home it has already drawn.
wait_home() {
  for _ in $(seq 1 $(($2 / 3))); do
    if find_node "$1" "What's new" >/dev/null; then
      WHATS_NEW=1
      "$RC" android press-button "$1" back >/dev/null
    elif { [ "${3:-}" != whats-new ] || [ -n "$WHATS_NEW" ]; } && find_node "$1" Home >/dev/null; then
      return 0
    fi
    sleep 3
  done
  return 1
}

# Launches the release app on session $1 and waits for Home; from the launcher if launch-app
# did not bring it up. With $2 = whats-new, What's new must have opened on the way.
release_home() {
  WHATS_NEW=
  "$RC" android permissions grant "$1" notifications --app "$RELEASE_PKG" >&2 || true
  launch "$1" "$RELEASE_PKG" PiDroid || return 1
  if ! wait_home "$1" 45 "${2:-}"; then
    echo "Home did not show after launch-app; trying the launcher" >&2
    "$RC" android press-button "$1" home >/dev/null
    sleep 2
    "$RC" android swipe "$1" 0.5 0.9 0.5 0.2 >/dev/null
    sleep 2
    local xy
    xy="$(find_node "$1" PiDroid)" || { echo "no launcher icon PiDroid" >&2; return 1; }
    # shellcheck disable=SC2086
    "$RC" android tap "$1" $xy >/dev/null
    if ! wait_home "$1" 60 "${2:-}"; then
      echo "no Home on $1 (What's new seen: ${WHATS_NEW:-no}, expected: ${2:-no})" >&2
      expect_node "$1" Home 3 || true
      return 1
    fi
  fi
  echo "Home shows on $1${WHATS_NEW:+, after the new-version page}"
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

# The steps of the test that follow the hand-installable step of kind $1.
steps_after() {
  local clean="the new release on a clean device"
  if [ "$1" = debug ]; then
    echo "the release update from the last release, $clean"
  else
    echo "$clean"
  fi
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
  THE UPGRADE TEST HAS NOT PASSED. --verify checks this step only; not run: $(steps_after "$3").
EOF
  exit 1
}

if [ "$MODE" = verify ]; then
  SESSIONS=()
  if [ "$VERIFY_KIND" = debug ]; then
    debug_suite "$VERIFY_SESSION" update_check || fail "update_check on $VERIFY_SESSION"
  else
    release_home "$VERIFY_SESSION" whats-new ||
      fail "no What's new and then Home on $VERIFY_SESSION (if the new release already ran there, run the whole test again)"
  fi
  echo "== verified $VERIFY_SESSION ($VERIFY_KIND), this step only; delete it with: runcloud android delete $VERIFY_SESSION =="
  echo "== THE UPGRADE TEST HAS NOT PASSED; not run: $(steps_after "$VERIFY_KIND") =="
  exit 0
fi

# --- versions, builds and the saved APKs ---
version_code() { # $1: x.y.z; as app/build.gradle.kts derives versionCode
  local major minor patch
  IFS=. read -r major minor patch <<<"$1"
  echo $((major * 10000 + minor * 100 + patch))
}
version_name() { sed -n 's/^ *versionName = "\(.*\)"$/\1/p' "$ROOT/ui/android/app/build.gradle.kts"; }
# The highest released version older than $1.
last_release() {
  local tag best=
  while read -r tag; do
    [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || continue
    [ "$(version_code "${tag#v}")" -lt "$(version_code "$1")" ] && best="${tag#v}"
  done < <(git -C "$ROOT" tag -l 'v*' --sort=v:refname)
  [ -n "$best" ] && echo "$best"
}

# Builds checkout $1's x86_64 debug APK and unsigned release APK into $2 as debug.apk and
# release.apk.
build_apks() {
  local src="$1" dest="$2" out apk
  out="$src/ui/android/app/build/outputs/apk"
  command -v flutter >/dev/null || { echo "flutter is not on PATH: run \`mise install\`, then this script through \`mise exec --\`" >&2; return 1; }
  : "${ANDROID_HOME:?set ANDROID_HOME}" "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
  # The release build compiles GeneratedPluginRegistrant without the dev-only plugins (test.sh).
  (cd "$src/ui" && flutter pub get >&2 && flutter build apk --release --config-only >&2) || return 1
  rm -rf "$out/release" "$out/debug"
  (
    unset PIDROID_KEYSTORE PIDROID_KEYSTORE_PASSWORD PIDROID_KEY_ALIAS PIDROID_KEY_PASSWORD PIDROID_JS_BUILT
    cd "$src/ui/android" &&
      ./gradlew -q -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 :app:assembleRelease :app:assembleDebug >&2
  ) || return 1
  mkdir -p "$dest"
  # Signed instead when the checkout has a keystore.properties; re-signed either way.
  apk="$out/release/app-release-unsigned.apk"
  [ -f "$apk" ] || apk="$out/release/app-release.apk"
  cp "$apk" "$dest/release.apk" && cp "$out/debug/app-debug.apk" "$dest/debug.apk"
}

# Whether version $1's saved APKs are whole and built from its tag's code. `commit` is written last.
saved_ok() {
  local dir="$APKS/$1" commit
  [ -s "$dir/commit" ] && commit="$(cat "$dir/commit")" &&
    (cd "$dir" && sha256sum --status -c SHA256SUMS) &&
    git -C "$ROOT" diff --quiet "$commit" "v$1" -- "${CODE[@]}" 2>/dev/null
}

# Whether what this checkout builds from is what tag v$1 builds from.
checkout_is() {
  git -C "$ROOT" diff --quiet "v$1" -- "${CODE[@]}" &&
    [ -z "$(git -C "$ROOT" status --porcelain -- "${CODE[@]}")" ]
}

# Builds version $1's APKs from its tag and saves them, unless saved already. A checkout whose code
# is the tag's is built in place; otherwise the tag is built in a temporary worktree (a full build).
save_release() {
  local version="$1" dir="$APKS/$1" src="$ROOT"
  if saved_ok "$version"; then
    echo "the APKs of $version are in $dir" >&2
    return 0
  fi
  git -C "$ROOT" rev-parse -q --verify "v$version^{commit}" >/dev/null ||
    fail "no tag v$version here: git fetch origin tag v$version"
  if ! checkout_is "$version"; then
    src="$WORK/src"
    git -C "$ROOT" worktree add --detach "$src" "v$version" >&2 || fail "no worktree of v$version"
  fi
  echo "== build the APKs of $version from v$version ==" >&2
  build_apks "$src" "$WORK/saved" || fail "the build of v$version"
  (cd "$WORK/saved" && sha256sum debug.apk release.apk >SHA256SUMS)
  mkdir -p "$dir" && rm -f "$dir/commit" &&
    cp "$WORK/saved/debug.apk" "$WORK/saved/release.apk" "$WORK/saved/SHA256SUMS" "$dir/" &&
    git -C "$ROOT" rev-parse "v$version^{commit}" >"$dir/commit" ||
    fail "could not save the APKs to $dir"
  saved_ok "$version" || fail "the APKs saved to $dir do not read back"
  echo "saved the APKs of $version to $dir" >&2
}

# Stale local tags could pick the wrong last release; --from names it.
if ! git -C "$ROOT" fetch -q --tags origin; then
  [ -n "$FROM" ] || fail "could not fetch tags from origin (or name the old release with --from)"
  echo "WARNING: could not fetch tags; using the local ones" >&2
fi
if [ "$MODE" = save ]; then
  save_release "$SAVE"
  exit 0
fi

NEW="$(version_name)"
[ -n "$NEW" ] || fail "no versionName in ui/android/app/build.gradle.kts"
if [ -z "$FROM" ] && git -C "$ROOT" rev-parse -q --verify "v$NEW^{commit}" >/dev/null && ! checkout_is "$NEW"; then
  fail "$NEW is released and this checkout differs from v$NEW: bump versionName first (or name an older release with --from)"
fi
OLD="${FROM:-$(last_release "$NEW")}" || fail "no released version older than $NEW (git fetch --tags)"
[ "$(version_code "$OLD")" -lt "$(version_code "$NEW")" ] || fail "--from $OLD is not older than $NEW"
echo "== upgrade test: $OLD to this checkout ($NEW) ==" >&2
started=$SECONDS
save_release "$OLD"
build_apks "$ROOT" "$WORK/new" || fail "the build of this checkout"

# --- one throwaway key (G15: emulator only) ---
command -v keytool >/dev/null || fail "keytool is missing (a JDK)"
head -c 24 /dev/urandom | base64 | tr -d '/+=' >"$WORK/key.pass"
keytool -genkeypair -keyalg RSA -keysize 4096 -validity 3650 -alias rehearsal \
  -dname "CN=PiDroid throwaway rehearsal key (emulator only)" \
  -storetype PKCS12 -keystore "$WORK/key.p12" \
  -storepass:file "$WORK/key.pass" -keypass:file "$WORK/key.pass" >/dev/null 2>&1 ||
  fail "keytool could not make the key"
FINGERPRINT="$(keytool -list -v -keystore "$WORK/key.p12" -storetype PKCS12 -storepass:file "$WORK/key.pass" -alias rehearsal 2>/dev/null |
  sed -n 's/^[[:space:]]*SHA256: //p' | tr -d ':' | tr 'A-F' 'a-f')"
[ -n "$FINGERPRINT" ] || fail "no fingerprint for the key"
apksigner="$ANDROID_HOME/build-tools/$(android_version android-buildTools)/apksigner"
resign() { # $1 APK, $2 output
  "$apksigner" sign --ks "$WORK/key.p12" --ks-type PKCS12 --ks-key-alias rehearsal --ks-pass "file:$WORK/key.pass" \
    --v1-signing-enabled false --v4-signing-enabled false --out "$2" "$1" || fail "apksigner could not sign $1"
}
for kind in debug release; do
  resign "$APKS/$OLD/$kind.apk" "$WORK/old-$kind.apk"
  resign "$WORK/new/$kind.apk" "$WORK/new-$kind.apk"
done

echo "== release-check on the new release ==" >&2
# The key is not the release key, so release-check runs from a copy whose committed fingerprint is
# the key's (the files it reads beside itself are copied too).
mkdir -p "$WORK/check/scripts" "$WORK/check/ui/android/gradle" "$WORK/check/docs/release"
cp "$ROOT/docs/release/known-limits.md" "$WORK/check/docs/release/"
cp "$ROOT/scripts/android-env.sh" "$ROOT/scripts/base-archive.mjs" "$WORK/check/scripts/"
cp "$ROOT/ui/android/gradle/libs.versions.toml" "$WORK/check/ui/android/gradle/"
sed "s/^RELEASE_CERT_SHA256=\".*\"\$/RELEASE_CERT_SHA256=\"$FINGERPRINT\"/" "$ROOT/scripts/release-check.sh" >"$WORK/check/scripts/release-check.sh"
grep -q "^RELEASE_CERT_SHA256=\"$FINGERPRINT\"\$" "$WORK/check/scripts/release-check.sh" || fail "could not set the key's fingerprint in the release-check copy"
PIDROID_RELEASE_CERT_SHA256="$FINGERPRINT" bash "$WORK/check/scripts/release-check.sh" --abi x86_64 "$WORK/new-release.apk" >&2
built=$SECONDS
echo "== builds and checks: $((built - started)) s ==" >&2

push() { # $1 file, $2 name; prints the asset id
  "$RC" asset push --name "$2" --json "$1" | json_field 'j.id ?? j.assetId ?? j.asset?.id'
}

echo "== debug: $OLD, update_seed; the new build over it, update_check ==" >&2
A_DO="$(push "$WORK/old-debug.apk" pidroid-update-debug-old)"
A_DN="$(push "$WORK/new-debug.apk" pidroid-update-debug-new)"
create --install-asset "$A_DO" || fail "create with the old debug APK ($A_DO)"
echo "debug $OLD on $EMU" >&2
debug_suite "$EMU" update_seed || fail "update_seed on the debug APK of $OLD"
STATE="$(save_state "$EMU")" || fail "delete --save-state of $EMU"
echo "saved state $STATE" >&2
create --restore-state "$STATE" --install-asset "$A_DN" ||
  fail "create --restore-state $STATE --install-asset $A_DN failed (the debug install over $OLD)"
echo "the new debug APK over $OLD on $EMU" >&2
debug_suite "$EMU" update_check || stop_for_hand_install "$EMU" "$A_DN" debug \
  "update_check failed on $EMU: the restore kept nothing, or the new APK did not go over $OLD"
"$RC" android delete "$EMU" >/dev/null

echo "== release: $OLD, Home; the new build over it, Home ==" >&2
A_RO="$(push "$WORK/old-release.apk" pidroid-update-release-old)"
A_RN="$(push "$WORK/new-release.apk" pidroid-update-release-new)"
create --install-asset "$A_RO" || fail "create with the old release APK ($A_RO)"
echo "release $OLD on $EMU" >&2
release_home "$EMU" || fail "the release $OLD shows no Home on $EMU"
STATE="$(save_state "$EMU")" || fail "delete --save-state of $EMU"
create --restore-state "$STATE" --install-asset "$A_RN" ||
  fail "create --restore-state $STATE --install-asset $A_RN failed (the release install over $OLD)"
echo "the new release over $OLD on $EMU" >&2
release_home "$EMU" whats-new ||
  stop_for_hand_install "$EMU" "$A_RN" release "the new release over $OLD did not reach Home on $EMU"
"$RC" android delete "$EMU" >/dev/null

echo "== release: the new build on a clean device ==" >&2
create --install-asset "$A_RN" || fail "create with the new release APK ($A_RN)"
release_home "$EMU" || fail "the new release shows no Home on a clean device ($EMU)"
"$RC" android delete "$EMU" >/dev/null
echo "== emulator steps: $((SECONDS - built)) s ==" >&2
echo "== UPGRADE TEST PASSED: $OLD to $NEW, debug data read back, release Home over it and on a clean device =="
