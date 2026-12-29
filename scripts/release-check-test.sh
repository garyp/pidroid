#!/usr/bin/env bash
# Tests of scripts/release-check.sh's certificate rules (Phase 4b Task 1, fix round 1 I1), on small
# APKs made here: the manifest of <any.apk> in a zip, unsigned and signed with throwaway keys.
#
#   scripts/release-check-test.sh <any.apk>
#
# Each RELEASE_CERT_SHA256 case runs a copy of release-check.sh in a temp dir with the constant set
# to the case's value (empty for "nothing committed"); the repository's copy is never changed. The
# keys live in that temp dir, which is removed on exit. Needs ANDROID_HOME, ANDROID_NDK_HOME (llvm-nm, for the Rolldown cases), keytool and zip.
# It also tests the two Rolldown steps and the base-archive and loose-bytecode steps
# on small stand-in libraries and APKs. Needs node and tar for the latter. The journey-hook step is
# tested on stand-in libraries too, and so is the
# trusted-bundle step.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$ROOT/scripts/android-env.sh"
SRC_APK="${1:?usage: $0 <any.apk>}"
: "${ANDROID_HOME:?set ANDROID_HOME}"
: "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
build_tools="$(android_version android-buildTools)"
apksigner="$ANDROID_HOME/build-tools/$build_tools/apksigner"
[ -x "$apksigner" ] || { echo "FAIL: no apksigner for build-tools '$build_tools' (ui/android/gradle/libs.versions.toml)" >&2; exit 1; }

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

# release-check.sh with RELEASE_CERT_SHA256 committed as $1 (empty: none), in its own tree.
committed_copy() {
  local dir="$T/committed-$1"
  mkdir -p "$dir/scripts" "$dir/ui/android/gradle"
  cp "$ROOT/ui/android/gradle/libs.versions.toml" "$dir/ui/android/gradle/"
  cp "$ROOT/scripts/android-env.sh" "$ROOT/scripts/base-archive.mjs" "$dir/scripts/"
  awk -v fp="$1" '/^RELEASE_CERT_SHA256="[0-9a-f]*"$/ { print "RELEASE_CERT_SHA256=\"" fp "\""; n++; next } { print } END { exit n != 1 }' \
    "$ROOT/scripts/release-check.sh" >"$dir/scripts/release-check.sh"
  chmod +x "$dir/scripts/release-check.sh"
  echo "$dir/scripts/release-check.sh"
}
PLAIN="$(committed_copy "")"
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

# --- Rolldown only in the converter's library; no stray cdylib in the APK ---
# Stand-in libraries: the checks read the crates' strings (and symbols where there are some), so a
# file holding a registry path stands for a library that links that crate.
mkdir "$T/rd"
printf 'a core with no build in it\n' >"$T/rd/core-clean.so"
printf 'x /cargo/registry/src/rolldown-1.5.0/src/bundler.rs y\n' >"$T/rd/conv.so"
printf 'a converter with no bundler\n' >"$T/rd/conv-empty.so"
printf 'panicked at /cargo/registry/src/rolldown_common-1.5.0/src/x.rs\n' >"$T/rd/core-rolldown.so"
printf 'panicked at pidroid-bundle/src/build.rs\n' >"$T/rd/core-build.so"
rd_case() { # name, pass|fail, pattern, core, converter
  local name="$1" want="$2" pattern="$3" out rc=0
  out="$("$PLAIN" --rolldown-only "$T/rd/$4" "$T/rd/$5" 2>&1)" || rc=$?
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
rd_case "rolldown: only in the converter" pass "rolldown check passed" core-clean.so conv.so
rd_case "rolldown: in the core" fail "libpidroid_core.so contains Rolldown" core-rolldown.so conv.so
rd_case "rolldown: the bundle build's code in the core" fail "libpidroid_core.so contains Rolldown" core-build.so conv.so
rd_case "rolldown: not in the converter (reads nothing)" fail "no Rolldown in .*conv-empty.so" core-clean.so conv-empty.so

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

# --- the base archive in the core library, and no loose bytecode ---
# Stand-in libraries: junk, a gzip tar as the real build writes (manifest.json, build-config.json, src/, and
# base-cache/<key>/ when prefilled), junk. The key's tree hash is the files' own unless the variant says otherwise.
mkdir "$T/ba"
mk_archive() { # variant: ok | none | loose | stale | two | nochunk | dirty
  local v="$1" d="$T/ba/$1"
  mkdir -p "$d/src"
  printf '{}\n' >"$d/build-config.json"
  printf 'export const a = 1;\n' >"$d/src/a.ts"
  node - "$ROOT/scripts/base-archive.mjs" "$d" "$v" <<'JS'
const [script, dir, variant] = process.argv.slice(2);
const fs = require("fs");
const { pathToFileURL } = require("url");
(async () => {
  const { treeHash } = await import(pathToFileURL(script).href);
  const files = new Map([["build-config.json", fs.readFileSync(`${dir}/build-config.json`)], ["src/a.ts", fs.readFileSync(`${dir}/src/a.ts`)]]);
  const commit = "a".repeat(40);
  const manifest = { files: {}, rolldown: "1.5.0", quickjs: "0.15.0", interface_version: 2, build_commit: commit, repo_commit: commit };
  if (variant === "dirty") Object.assign(manifest, { build_commit: `${commit}-dirty`, repo_commit: "b".repeat(40) });
  fs.writeFileSync(`${dir}/manifest.json`, JSON.stringify(manifest));
  if (variant === "loose") fs.writeFileSync(`${dir}/agent.qbc`, "bytecode");
  if (variant === "none") return;
  fs.mkdirSync(`${dir}/base-cache`, { recursive: true });
  fs.writeFileSync(`${dir}/base-cache/version`, "2");
  for (const key of variant === "two" ? ["a".repeat(64), "b".repeat(64)] : ["a".repeat(64)]) {
    const entry = `${dir}/base-cache/${key}`;
    fs.mkdirSync(`${entry}/chunks`, { recursive: true });
    const tree_hash = variant === "stale" ? "0".repeat(64) : treeHash(files);
    fs.writeFileSync(`${entry}/index.json`, JSON.stringify({ key: { tree_hash, rolldown: "1.5.0", quickjs: "0.15.0", interface: 2 } }));
    fs.writeFileSync(`${entry}/derived.json`, "{}");
    fs.writeFileSync(`${entry}/entry.qbc`, "entry bytecode");
    if (variant !== "nochunk") fs.writeFileSync(`${entry}/chunks/0000.qbc`, "chunk bytecode");
  }
})();
JS
  local members=(manifest.json build-config.json src)
  [ ! -d "$d/base-cache" ] || members+=(base-cache)
  [ ! -f "$d/agent.qbc" ] || members+=(agent.qbc)
  tar -C "$d" -czf "$d.tgz" "${members[@]}"
  { head -c 3000 /dev/urandom; cat "$d.tgz"; head -c 3000 /dev/urandom; } >"$T/ba/$v.so"
}
for v in ok none loose stale two nochunk dirty; do mk_archive "$v"; done
printf 'a library with no archive in it\n' >"$T/ba/empty.so"
ba_case() { # name, pass|fail, pattern, release core
  local out rc=0
  out="$("$PLAIN" --base-archive-only "$T/ba/$4" 2>&1)" || rc=$?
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
ba_case "base archive: prefilled for its own tree" pass "base archive check passed" ok.so
ba_case "base archive: none in the core" fail "no base archive" empty.so
ba_case "base archive: no base-cache/" fail "has no base-cache/" none.so
ba_case "base archive: bytecode outside base-cache/" fail "outside base-cache/: agent.qbc" loose.so
ba_case "base archive: an entry for another tree" fail "for another tree" stale.so
ba_case "base archive: two entries" fail "2 entries, not one" two.so
ba_case "base archive: an entry with no chunks" fail "no chunk bytecode" nochunk.so
# PIDROID_RELEASE_COMMIT is the commit a release is built from: the archive must be of its clean tree.
PIDROID_RELEASE_COMMIT="$(printf 'a%.0s' {1..40})" ba_case "release commit: the archive is of it" pass "base archive check passed" ok.so
PIDROID_RELEASE_COMMIT="$(printf 'a%.0s' {1..40})" ba_case "release commit: built from a changed tree" fail "-dirty" dirty.so
PIDROID_RELEASE_COMMIT="$(printf 'c%.0s' {1..40})" ba_case "release commit: built from another commit" fail "not c\{40\}" ok.so

mkdir -p "$T/loose/assets"
echo x >"$T/loose/classes.dex"
(cd "$T/loose" && zip -q "$T/bytecode-ok.apk" classes.dex)
echo x >"$T/loose/assets/agent.qbc"
(cd "$T/loose" && zip -q "$T/bytecode-agent.apk" classes.dex assets/agent.qbc)
mkdir -p "$T/loose/assets/chunks"
echo x >"$T/loose/assets/chunks/0000.qbc"
(cd "$T/loose" && zip -q "$T/bytecode-chunk.apk" classes.dex assets/chunks/0000.qbc)
loose_case() { # name, pass|fail, pattern, apk
  local out rc=0
  out="$("$PLAIN" --loose-bytecode-only "$4" 2>&1)" || rc=$?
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
loose_case "bytecode: none in the APK" pass "loose-bytecode check passed" "$T/bytecode-ok.apk"
loose_case "bytecode: an agent.qbc in the APK" fail "assets/agent.qbc" "$T/bytecode-agent.apk"
loose_case "bytecode: a chunks/*.qbc in the APK" fail "assets/chunks/0000.qbc" "$T/bytecode-chunk.apk"

# --- the journey test hooks ---
mkdir -p "$T/jh"
printf 'x sourceLoopInstall x sourceRestartAgent x pidroid-journey-loop-at-load x\n' >"$T/jh/all.so"
printf 'x sourceLoopInstall x sourceRestartAgent x\n' >"$T/jh/no-marker.so"
printf 'x pidroid-journey-loop-at-load x\n' >"$T/jh/marker-only.so"
printf 'x githubMockOrigin x\n' >"$T/jh/github-mock.so"
printf 'a release core with none of them\n' >"$T/jh/clean.so"
hooks_case() { # name, pass|fail, pattern, release core
  local out rc=0
  out="$("$PLAIN" --journey-hooks-only "$T/jh/$4" 2>&1)" || rc=$?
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
hooks_case "journey hooks: none in the release core" pass "journey hooks check passed" clean.so
hooks_case "journey hooks: all three in the release core" fail "contains the journey hook 'sourceLoopInstall'" all.so
hooks_case "journey hooks: the install and restart ops in the release core" fail "contains the journey hook 'sourceLoopInstall'" no-marker.so
hooks_case "journey hooks: the loop marker in the release core" fail "contains the journey hook 'pidroid-journey-loop-at-load'" marker-only.so
hooks_case "journey hooks: the GitHub mock key in the release core" fail "contains the journey hook 'githubMockOrigin'" github-mock.so

# --- the trusted bundle ---
mkdir -p "$T/tb"
printf 'x pidroid-trusted-bundle x\n' >"$T/tb/bundle.so"
printf 'x pidroid-trusted-bundle x rule 0 refused x\n' >"$T/tb/filler.so"
printf 'a runtime library without it\n' >"$T/tb/none.so"
trusted_case() { # name, pass|fail, pattern, release runtime library
  local out rc=0
  out="$("$PLAIN" --trusted-bundle-only "$T/tb/$4" 2>&1)" || rc=$?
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
trusted_case "trusted bundle: in the release runtime library" pass "trusted bundle check passed" bundle.so
trusted_case "trusted bundle: missing" fail "no trusted bundle" none.so
trusted_case "trusted bundle: built to start the process" fail "has the trusted process's filler" filler.so

if [ "$failures" -gt 0 ]; then
  echo "FAIL: $failures release-check case(s)" >&2
  exit 1
fi
echo "== release-check certificate, Rolldown, stray-library, base-archive, loose-bytecode, journey-hook and trusted-bundle cases passed =="
