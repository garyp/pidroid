#!/usr/bin/env bash
# Tests of scripts/release-check.sh's certificate rules (Phase 4b Task 1, fix round 1 I1), on small
# APKs made here: the manifest of <any.apk> in a zip, unsigned and signed with throwaway keys.
#
#   scripts/release-check-test.sh <any.apk>
#
# A committed RELEASE_CERT_SHA256 is tested on a copy of release-check.sh in a temp dir with the
# constant filled in; the repository's copy is never changed. The keys live in that temp dir, which
# is removed on exit. Needs ANDROID_HOME, ANDROID_NDK_HOME (llvm-nm, for the Rolldown cases), keytool and zip.
# It also tests the two Rolldown steps (Phase 7 Task 5) on small stand-in libraries and APKs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_APK="${1:?usage: $0 <any.apk>}"
: "${ANDROID_HOME:?set ANDROID_HOME}"
: "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
build_tools="$(sed -n 's/^ *buildToolsVersion = "\([0-9.]*\)".*/\1/p' "$ROOT/ui/android/app/build.gradle.kts")"
apksigner="$ANDROID_HOME/build-tools/$build_tools/apksigner"
[ -x "$apksigner" ] || { echo "FAIL: no apksigner for buildToolsVersion '$build_tools'" >&2; exit 1; }

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT

# The fixture: the APK's binary manifest alone.
mkdir "$T/fx"
unzip -p "$SRC_APK" AndroidManifest.xml >"$T/fx/AndroidManifest.xml"
(cd "$T/fx" && zip -q "$T/unsigned.apk" AndroidManifest.xml)

key() { # name, DN; prints the certificate's SHA-256
  local pass
  pass="$(head -c 18 /dev/urandom | base64 | tr -d '/+=')"
  printf '%s' "$pass" >"$T/$1.pass"
  keytool -genkeypair -keyalg RSA -keysize 2048 -validity 3650 -storetype PKCS12 \
    -keystore "$T/$1.p12" -storepass "$pass" -keypass "$pass" -alias "$1" -dname "$2" >/dev/null 2>&1
  keytool -exportcert -keystore "$T/$1.p12" -storepass "$pass" -alias "$1" 2>/dev/null | sha256sum | cut -d' ' -f1
}
sign() { # key, output apk
  cp "$T/unsigned.apk" "$2"
  "$apksigner" sign --ks "$T/$1.p12" --ks-pass "file:$T/$1.pass" --v1-signing-enabled false \
    --v2-signing-enabled true --v3-signing-enabled true --min-sdk-version 24 "$2" 2>/dev/null
}
FP_A="$(key a 'CN=release-check test key a')"
FP_B="$(key b 'CN=release-check test key b')"
key dbg 'CN=Android Debug,O=Android,C=US' >/dev/null
sign a "$T/signed-a.apk"
sign dbg "$T/signed-debug.apk"

# release-check.sh with RELEASE_CERT_SHA256 committed as $1, in its own tree.
committed_copy() {
  local dir="$T/committed-$1"
  mkdir -p "$dir/scripts" "$dir/ui/android/app"
  cp "$ROOT/ui/android/app/build.gradle.kts" "$dir/ui/android/app/"
  awk -v fp="$1" '/^RELEASE_CERT_SHA256=""$/ { print "RELEASE_CERT_SHA256=\"" fp "\""; n++; next } { print } END { exit n != 1 }' \
    "$ROOT/scripts/release-check.sh" >"$dir/scripts/release-check.sh"
  chmod +x "$dir/scripts/release-check.sh"
  echo "$dir/scripts/release-check.sh"
}
PLAIN="$ROOT/scripts/release-check.sh"
COMMITTED_A="$(committed_copy "$FP_A")"

failures=0
# case <name> <pass|fail> <output pattern> <env FP or -> <script> <apk>
case_() {
  local name="$1" want="$2" pattern="$3" env="$4" script="$5" apk="$6" out rc=0
  if [ "$env" = - ]; then
    out="$(env -u PIDROID_RELEASE_CERT_SHA256 "$script" --certificate-only "$apk" 2>&1)" || rc=$?
  else
    out="$(PIDROID_RELEASE_CERT_SHA256="$env" "$script" --certificate-only "$apk" 2>&1)" || rc=$?
  fi
  local got=pass
  [ "$rc" = 0 ] || got=fail
  if [ "$got" = "$want" ] && grep -q -- "$pattern" <<<"$out"; then
    echo "ok   $name ($got)"
  else
    echo "FAIL $name: wanted $want matching '$pattern', got $got (exit $rc):" >&2
    sed 's/^/     /' <<<"$out" >&2
    failures=$((failures + 1))
  fi
}

case_ "unsigned, nothing committed or set" pass "^unsigned" - "$PLAIN" "$T/unsigned.apk"
case_ "unsigned, fingerprint committed" pass "^unsigned" - "$COMMITTED_A" "$T/unsigned.apk"
case_ "unsigned, PIDROID_RELEASE_CERT_SHA256 set" fail "unsigned, but PIDROID_RELEASE_CERT_SHA256" "$FP_A" "$PLAIN" "$T/unsigned.apk"
case_ "unsigned, committed and the same fingerprint set" fail "unsigned, but PIDROID_RELEASE_CERT_SHA256" "$FP_A" "$COMMITTED_A" "$T/unsigned.apk"
case_ "signed with the committed certificate" pass "(the release certificate)" - "$COMMITTED_A" "$T/signed-a.apk"
case_ "signed, another certificate committed" fail "not the release certificate $FP_B" - "$(committed_copy "$FP_B")" "$T/signed-a.apk"
case_ "signed, another certificate set" fail "not the release certificate $FP_B" "$FP_B" "$PLAIN" "$T/signed-a.apk"
case_ "signed, set (colons, upper case) as the certificate" pass "(the release certificate)" \
  "$(tr 'a-f' 'A-F' <<<"$FP_A" | sed 's/../&:/g; s/:$//')" "$PLAIN" "$T/signed-a.apk"
case_ "signed, set differs from committed" fail "differs from the committed" "$FP_B" "$COMMITTED_A" "$T/signed-a.apk"
case_ "signed, nothing committed or set" pass "NOTE: no release fingerprint" - "$PLAIN" "$T/signed-a.apk"
case_ "signed with an Android Debug certificate" fail "Android debug certificate" - "$PLAIN" "$T/signed-debug.apk"

# --- Rolldown only in the converter's library; no stray cdylib in the APK (Phase 7 Task 5) ---
# Stand-in libraries: the checks read the crates' strings (and symbols where there are some), so a
# file holding a registry path stands for a library that links that crate.
mkdir "$T/rd"
printf 'a core with no build in it\n' >"$T/rd/core-clean.so"
printf 'a debug core\n' >"$T/rd/dbgcore-clean.so"
printf 'x /cargo/registry/src/rolldown-1.5.0/src/bundler.rs y\n' >"$T/rd/conv.so"
printf 'x /cargo/registry/src/rolldown-1.5.0/src/bundler.rs y\n' >"$T/rd/dbgconv.so"
printf 'a converter with no bundler\n' >"$T/rd/conv-empty.so"
printf 'panicked at /cargo/registry/src/rolldown_common-1.5.0/src/x.rs\n' >"$T/rd/core-rolldown.so"
printf 'panicked at pidroid-bundle/src/build.rs\n' >"$T/rd/core-build.so"
rd_case() { # name, pass|fail, pattern, core, control core, converter, control converter
  local name="$1" want="$2" pattern="$3" out rc=0
  out="$("$PLAIN" --rolldown-only "$T/rd/$4" "$T/rd/$5" "$T/rd/$6" "$T/rd/$7" 2>&1)" || rc=$?
  local got=pass
  [ "$rc" = 0 ] || got=fail
  if [ "$got" = "$want" ] && grep -q -- "$pattern" <<<"$out"; then
    echo "ok   $name ($got)"
  else
    echo "FAIL $name: wanted $want matching '$pattern', got $got (exit $rc):" >&2
    sed 's/^/     /' <<<"$out" >&2
    failures=$((failures + 1))
  fi
}
rd_case "rolldown: only in the converter" pass "rolldown check passed" core-clean.so dbgcore-clean.so conv.so dbgconv.so
rd_case "rolldown: in the release core" fail "libpidroid_core.so contains Rolldown" core-rolldown.so dbgcore-clean.so conv.so dbgconv.so
rd_case "rolldown: in the control core" fail "libpidroid_core.so contains Rolldown" core-clean.so core-rolldown.so conv.so dbgconv.so
rd_case "rolldown: the bundle build's code in the core" fail "libpidroid_core.so contains Rolldown" core-build.so dbgcore-clean.so conv.so dbgconv.so
rd_case "rolldown: not in the release converter (reads nothing)" fail "no Rolldown in .*conv-empty.so" core-clean.so dbgcore-clean.so conv-empty.so dbgconv.so
rd_case "rolldown: not in the control converter (reads nothing)" fail "no Rolldown in .*conv-empty.so" core-clean.so dbgcore-clean.so conv.so conv-empty.so

mkdir -p "$T/stray/lib/arm64-v8a"
for l in libpidroid_core.so libpidroid_convert.so libflutter.so; do echo x >"$T/stray/lib/arm64-v8a/$l"; done
(cd "$T/stray" && zip -q "$T/libs-ok.apk" lib/arm64-v8a/*)
echo x >"$T/stray/lib/arm64-v8a/liboxc_sourcemap-0123456789abcdef.so"
(cd "$T/stray" && zip -q "$T/libs-stray.apk" lib/arm64-v8a/*)
stray_case() { # name, pass|fail, pattern, apk
  local out rc=0
  out="$("$PLAIN" --stray-libs-only "$4" 2>&1)" || rc=$?
  local got=pass
  [ "$rc" = 0 ] || got=fail
  if [ "$got" = "$2" ] && grep -q -- "$3" <<<"$out"; then
    echo "ok   $1 ($got)"
  else
    echo "FAIL $1: wanted $2 matching '$3', got $got (exit $rc):" >&2
    sed 's/^/     /' <<<"$out" >&2
    failures=$((failures + 1))
  fi
}
stray_case "libraries: ours and Flutter's only" pass "stray-library check passed" "$T/libs-ok.apk"
stray_case "libraries: liboxc_sourcemap packaged" fail "liboxc_sourcemap-0123456789abcdef.so" "$T/libs-stray.apk"

if [ "$failures" -gt 0 ]; then
  echo "FAIL: $failures release-check case(s)" >&2
  exit 1
fi
echo "== release-check certificate, Rolldown and stray-library cases passed =="
