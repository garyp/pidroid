#!/usr/bin/env bash
# The release checks (W2, W9, class D; Phase 4b Task 1, preflight R1), on one release APK: the
# exact file to publish.
#
#   scripts/release-check.sh [--abi <abi>] <release.apk>
#   scripts/release-check.sh --certificate-only <apk>   (the certificate step alone; for its tests)
#   scripts/release-check.sh --rolldown-only <core.so> <convert.so>
#   scripts/release-check.sh --stray-libs-only <apk>    (the two Rolldown steps alone; for their tests)
#   scripts/release-check.sh --base-archive-only <core.so>     (the base archive step alone; for its tests)
#   scripts/release-check.sh --journey-hooks-only <core.so>    (the journey test hooks step alone; for its tests)
#   scripts/release-check.sh --trusted-bundle-only <runtime.so>   (the trusted bundle step alone; for its tests)
#   scripts/release-check.sh --loose-bytecode-only <apk>   (the no-loose-bytecode step alone; for its tests)
#
# `--abi` is the one ABI the release APK must carry (default `arm64-v8a`, Decision 32; test.sh
# checks its x86_64 build with `--abi x86_64`). Where a grep must find nothing in one library, a
# grep of the same kind must find something the release ships (the core's JNI entry, Rolldown and
# the decoders in the converter, rquickjs in the runtime, the codemode prelude), so a stripped or
# renamed library cannot make a check pass by reading nothing.
#
# Run it with the environment the release was built with: `PIDROID_OPENAI_SIWC_CLIENT_ID` decides
# whether Sign in with ChatGPT may be in the core (Decision 17), and `PIDROID_RELEASE_CERT_SHA256`
# (or RELEASE_CERT_SHA256 below, once committed) the certificate a signed APK must carry.
#
# Fails (exit 1) if, in the release APK:
#   - the third-party notices are missing or list 100 packages or fewer, or the bundled known limits differ from
#     docs/release/known-limits.md;
#   - the manifest is debuggable, names a `pidroid-debug` scheme, SelfTestActivity or
#     TestDocumentsProvider, has a package other than `app.pidroid`, exports a component other
#     than `.MainActivity` and `.signin.SignInReturnActivity`, or does not name
#     `io.anytype.apibridge.BIND` exactly once (the bridge client's `<queries>`) and
#     `io.anytype.apibridge.APPROVE` never;
#   - the libraries are not exactly the four, for `--abi` only, or keep their symbol tables;
#   - libpidroid_core.so exports a debug, converter, codemode or runtime-child JNI entry, holds
#     html2text, an image decoder, oxc, codemode's VM, rquickjs or the Anytype test pin, or holds
#     `pidroid-test-client`, or `Sign in with ChatGPT` or `dynamic_agent_client` while
#     `PIDROID_OPENAI_SIWC_CLIENT_ID` is unset or empty;
#   - libpidroid_core.so holds Rolldown or the bundle build's code (the JS build runs only in the
#     converter's library, which is where the check finds Rolldown), or the APK packages a library besides the four and Flutter's (cargo-ndk
#     also writes `liboxc_sourcemap-*.so`, a cdylib of Rolldown's dependencies);
#   - libpidroid_core.so holds no base archive (`base.tar.gz`, embedded in the library: PiDroid's JS as source) or
#     one without a `base-cache/` entry built from its own tree (the prefilled bytecode cache), or
#     the APK packages a precompiled `agent.qbc` or `chunks/*.qbc` anywhere (the only bytecode is the archive's
#     own `base-cache/`);
#   - `PIDROID_RELEASE_COMMIT` is set (the Release workflow) and the archive was not built from that commit's clean
#     tree: the source the app ships would differ from the release's tag;
#   - libpidroid_core.so holds a journey test hook (the debug ops `sourceLoopInstall`, `sourceSetAside` and `sourceRestartAgent`,
#     which install the one looping source change that skips the smoke gate, or the marker of the code it installs);
#   - libpidroid_codemode.so or libpidroid_runtime.so holds pidroid-core, or the runtime's
#     library has the hostile test modes;
#   - libpidroid_runtime.so lacks the trusted bundle, or holds its filler (a library built to start the idle
#     trusted process, which the release build does not);
#   - it is signed with an Android debug certificate or v1's public keystore, with JAR (v1)
#     signing, without v2 and v3, or, when a fingerprint is committed or set, with another
#     certificate;
#   - it is unsigned while PIDROID_RELEASE_CERT_SHA256 is set (that run checks the signed release).
# Otherwise an unsigned APK passes the certificate step with a note (it cannot be installed), even
# with RELEASE_CERT_SHA256 committed, so test.sh's unsigned build keeps passing. The last
# line is the APK's SHA-256, for docs/release/checklist.md.
#
# Needs ANDROID_HOME (aapt2 and apksigner of the build-tools in ui/android/gradle/libs.versions.toml), ANDROID_NDK_HOME
# (llvm-nm, llvm-readelf), unzip and node.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$ROOT/scripts/android-env.sh"
# The release certificate's SHA-256 (64 lowercase hex digits; public). Every signed release APK
# must carry it.
RELEASE_CERT_SHA256="e515cb20c5f944820f74895f14f4dc4b006611c0709014ce7729e6bdb7ef2d62"
# v1's public keystore (`src-tauri/android/debug.keystore` on `main`, alias androiddebugkey,
# CN=Android Debug): it signed `app.pidroid` before, so no v2 release may use it.
V1_CERT_SHA256=d217928cb08a8f55633f6f0e8d23b25e3b045493b5cc3c09a031b592d063c0a5

ABI=arm64-v8a
APK=
CERT_ONLY=0
ROLLDOWN_ONLY=0
STRAY_ONLY=0
ARCHIVE_ONLY=0
HOOKS_ONLY=0
LOOSE_ONLY=0
TRUSTED_ONLY=0
ARCHIVE_LIBS=()
ROLLDOWN_LIBS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --rolldown-only)
      [ $# -eq 3 ] || { echo "usage: $0 --rolldown-only <core.so> <convert.so>" >&2; exit 2; }
      ROLLDOWN_ONLY=1; ROLLDOWN_LIBS=("$2" "$3"); shift 3 ;;
    --stray-libs-only) STRAY_ONLY=1; shift ;;
    --loose-bytecode-only) LOOSE_ONLY=1; shift ;;
    --base-archive-only)
      [ $# -eq 2 ] || { echo "usage: $0 --base-archive-only <core.so>" >&2; exit 2; }
      ARCHIVE_ONLY=1; ARCHIVE_LIBS=("$2"); shift 2 ;;
    --journey-hooks-only)
      [ $# -eq 2 ] || { echo "usage: $0 --journey-hooks-only <core.so>" >&2; exit 2; }
      HOOKS_ONLY=1; ARCHIVE_LIBS=("$2"); shift 2 ;;
    --trusted-bundle-only)
      [ $# -eq 2 ] || { echo "usage: $0 --trusted-bundle-only <runtime.so>" >&2; exit 2; }
      TRUSTED_ONLY=1; ARCHIVE_LIBS=("$2"); shift 2 ;;
    --abi) ABI="${2:?--abi needs an ABI}"; shift 2 ;;
    --certificate-only) CERT_ONLY=1; shift ;;
    -*) echo "usage: $0 [--abi <abi>] <release.apk> | $0 --certificate-only <apk>" >&2; exit 2 ;;
    *) [ -z "$APK" ] || { echo "usage: one release APK" >&2; exit 2; }; APK="$1"; shift ;;
  esac
done
if [ "$ROLLDOWN_ONLY" = 1 ]; then
  [ -z "$APK" ] || { echo "usage: --rolldown-only takes two libraries, no APK" >&2; exit 2; }
elif [ "$ARCHIVE_ONLY" = 1 ] || [ "$HOOKS_ONLY" = 1 ] || [ "$TRUSTED_ONLY" = 1 ]; then
  [ -z "$APK" ] || { echo "usage: --base-archive-only, --journey-hooks-only and --trusted-bundle-only take one library, no APK" >&2; exit 2; }
elif [ -z "$APK" ]; then
  echo "usage: $0 [--abi <abi>] <release.apk> | $0 --certificate-only <apk>" >&2
  exit 2
fi
fail() {
  echo "FAIL: $*" >&2
  exit 1
}
for f in ${APK:+"$APK"} ${ROLLDOWN_LIBS[@]+"${ROLLDOWN_LIBS[@]}"} ${ARCHIVE_LIBS[@]+"${ARCHIVE_LIBS[@]}"}; do
  [ -s "$f" ] || fail "$f is missing or empty"
done
# The signing certificate of $APK (apksigner verify).
check_certificate() {
  echo "== the signing certificate =="
  local committed explicit expected verify signers dn sha
  committed="$(tr -d ':' <<<"$RELEASE_CERT_SHA256" | tr 'A-F' 'a-f')"
  explicit="$(tr -d ':' <<<"${PIDROID_RELEASE_CERT_SHA256:-}" | tr 'A-F' 'a-f')"
  if [ -n "$committed" ] && [ -n "$explicit" ] && [ "$explicit" != "$committed" ]; then
    fail "PIDROID_RELEASE_CERT_SHA256 differs from the committed RELEASE_CERT_SHA256"
  fi
  # A signed APK is always compared with the fingerprint, committed or set. An unsigned one (test.sh,
  # a build before signing) fails only when PIDROID_RELEASE_CERT_SHA256 is set: that run says the
  # file is the signed release.
  expected="${explicit:-$committed}"
  # --min-sdk-version 24: with the APK's own minSdk (36) apksigner checks only the v3 block and
  # reports v2 as false even when it is there; from API 24 it checks v2 and v3 (and needs no v1).
  if verify="$("$apksigner" verify -v --print-certs --min-sdk-version 24 "$APK" 2>&1)"; then
    # One signer, one certificate. apksigner -v prints "Number of signers: N" and the certificate as
    # "Signer #1 certificate SHA-256 digest: <hex>", or per scheme as "V2 Signer: certificate ..."
    # (both seen with build-tools 36.0.0).
    signers="$(sed -n 's/^Number of signers: //p' <<<"$verify")"
    [ "$signers" = 1 ] || fail "${signers:-0} signers, not one"
    cert_field() { sed -En "s/^(Signer #1 |V[0-9.]+ Signer: )certificate $1: //p" <<<"$verify" | sort -u; }
    dn="$(cert_field DN)"
    sha="$(cert_field 'SHA-256 digest')"
    [ -n "$sha" ] && [ "$(wc -l <<<"$sha")" = 1 ] || fail "not exactly one signing certificate: ${sha:-none found}"
    [ "$(wc -l <<<"$dn")" = 1 ] || fail "more than one certificate DN: $dn"
    grep -qx 'Verified using v1 scheme (JAR signing): false' <<<"$verify" || fail "the APK has a JAR (v1) signature"
    grep -qx 'Verified using v2 scheme (APK Signature Scheme v2): true' <<<"$verify" || fail "the APK has no v2 signature"
    grep -qx 'Verified using v3 scheme (APK Signature Scheme v3): true' <<<"$verify" || fail "the APK has no v3 signature"
    case "$dn" in *"CN=Android Debug"*) fail "signed with an Android debug certificate ($dn)" ;; esac
    [ "$sha" != "$V1_CERT_SHA256" ] || fail "signed with v1's public keystore"
    if [ -n "$expected" ] && [ "$sha" != "$expected" ]; then
      fail "the certificate is $sha, not the release certificate $expected"
    fi
    echo "signed (v2, v3): $dn"
    echo "certificate SHA-256: $sha${expected:+ (the release certificate)}"
    [ -n "$expected" ] || echo "NOTE: no release fingerprint is committed or set: the certificate was not compared"
  elif grep -q 'DOES NOT VERIFY' <<<"$verify" && grep -q -i 'no signature\|Missing META-INF/MANIFEST.MF\|not signed\|No APK Signature' <<<"$verify"; then
    [ -z "$explicit" ] || fail "unsigned, but PIDROID_RELEASE_CERT_SHA256 expects the release certificate $explicit"
    echo "unsigned (it cannot be installed; sign it with the release key, then run this again)"
  else
    printf '%s\n' "$verify" >&2
    fail "apksigner could not verify $APK"
  fi
}

# Rolldown (the JS build) lives only in the converter's library: the core holds neither Rolldown's
# crates nor pidroid-bundle's build modules, whatever cargo unified the `build` feature into (a package
# that builds with pidroid-convert in its graph sees it on). Reads the crates' strings (panic locations,
# registry paths) and, where symbols are kept, llvm-nm. The converter must show Rolldown the same way,
# so the check reads something.
# check_rolldown_isolation <core.so> <convert.so>
check_rolldown_isolation() {
  local core="$1" conv="$2"
  local paths='rolldown[a-z_]*-[0-9]+\.[0-9]+\.[0-9]+/src|pidroid-bundle/src/(build|checks|config|plugins|treefs)\.rs|bundle/src/(build|checks|config|plugins|treefs)\.rs'
  local syms='rolldown[a-z_]*::|pidroid_bundle::(build|checks|config|plugins|treefs)::'
  echo "== Rolldown only in libpidroid_convert.so =="
  if "$nm" -C "$core" 2>/dev/null | grep -E "$syms" >/dev/null || grep -a -q -E "$paths" "$core"; then
    fail "libpidroid_core.so contains Rolldown or the bundle build ($core)"
  fi
  grep -a -q -E 'rolldown[a-z_]*-[0-9]+\.[0-9]+\.[0-9]+/src' "$conv" || fail "no Rolldown in $conv: the Rolldown check reads nothing"
}

# Nothing but the four libraries and Flutter's is packaged: cargo-ndk copies every cdylib a build
# writes, and Rolldown's dependency oxc_sourcemap is one (`liboxc_sourcemap-*.so`).
# check_no_stray_libs <apk libs listing: unzip -Z1 | grep '^lib/'>
check_no_stray_libs() {
  local stray
  stray="$(grep -E '(^|/)lib(oxc|rolldown)[^/]*\.so$' <<<"$1" || true)"
  [ -z "$stray" ] || fail "the APK packages libraries that are not ours: $(tr '\n' ' ' <<<"$stray")"
}

# PiDroid's JS ships as source in the base archive (`base.tar.gz`), which `include_bytes!` embeds in
# libpidroid_core.so: there is no such file in the APK, so the archive is found in the library. It must hold a
# prefilled cache entry for its own tree, and no bytecode outside `base-cache/` (scripts/base-archive.mjs).
# check_base_archive <core.so>
check_base_archive() {
  local out
  echo "== the base archive: its prefilled cache, and no other bytecode =="
  if ! out="$(node "$ROOT/scripts/base-archive.mjs" check "$1" ${PIDROID_RELEASE_COMMIT:+"$PIDROID_RELEASE_COMMIT"} 2>&1)"; then
    printf '%s\n' "$out" >&2
    # What the build changed, when the archive is not of the release's clean tree.
    if [ -n "${PIDROID_RELEASE_COMMIT:-}" ]; then git -C "$ROOT" status --short >&2 || true; fi
    fail "the base archive check failed for $1"
  fi
  echo "$out"
}
# The APK packages no precompiled bundle: no `agent.qbc`, no `chunks/*.qbc`, no `.qbc` file at all (the cache entry's
# bytecode is inside the archive, inside the library).
# check_journey_hooks <core.so>: the journey `looping_edit_watchdog`'s hook, which skips the smoke gate for one
# fixed looping change, is a debug op of the test-hooks core: the release core holds neither its name, nor the name
# of the op that restarts the agent for it, nor the marker of the code it installs. Nor does it hold the init key that
# points GitHub at a mock.
check_journey_hooks() {
  echo "== libpidroid_core.so: no journey test hooks =="
  local s
  for s in sourceLoopInstall sourceRestartAgent sourceSetAside pidroid-journey-loop-at-load githubMockOrigin; do
    if grep -a -q -F "$s" "$1"; then fail "the release libpidroid_core.so contains the journey hook '$s'"; fi
  done
}

# The trusted bundle (runtime-js/trusted, compiled by core/runtime/build.rs) is in the release's runtime library,
# though the release does not start the process, so that its packaging cannot break unseen. The filler, which a
# library built to start the process carries, is not.
# check_trusted_bundle <runtime.so>
check_trusted_bundle() {
  echo "== libpidroid_runtime.so: the trusted bundle, without its filler =="
  grep -a -q -F pidroid-trusted-bundle "$1" || fail "no trusted bundle in the release libpidroid_runtime.so"
  if grep -a -q -F 'rule 0 refused' "$1"; then
    fail "the release libpidroid_runtime.so has the trusted process's filler (built with trusted-process)"
  fi
}

# check_no_loose_bytecode <apk file listing: unzip -Z1>
check_no_loose_bytecode() {
  local loose
  loose="$(grep -E '\.qbc$' <<<"$1" || true)"
  [ -z "$loose" ] || fail "the APK packages precompiled bytecode: $(tr '\n' ' ' <<<"$loose")"
}

if [ "$TRUSTED_ONLY" = 1 ]; then
  check_trusted_bundle "${ARCHIVE_LIBS[@]}"
  echo "== trusted bundle check passed (--trusted-bundle-only: no other release check ran) =="
  exit 0
fi
if [ "$HOOKS_ONLY" = 1 ]; then
  check_journey_hooks "${ARCHIVE_LIBS[@]}"
  echo "== journey hooks check passed (--journey-hooks-only: no other release check ran) =="
  exit 0
fi
if [ "$ARCHIVE_ONLY" = 1 ]; then
  check_base_archive "${ARCHIVE_LIBS[@]}"
  echo "== base archive check passed (--base-archive-only: no other release check ran) =="
  exit 0
fi
if [ "$LOOSE_ONLY" = 1 ]; then
  check_no_loose_bytecode "$(unzip -Z1 "$APK")"
  echo "== loose-bytecode check passed (--loose-bytecode-only: no other release check ran) =="
  exit 0
fi
if [ "$ROLLDOWN_ONLY" = 1 ]; then
  : "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
  nm="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm"
  check_rolldown_isolation "${ROLLDOWN_LIBS[@]}"
  echo "== rolldown check passed (--rolldown-only: no other release check ran) =="
  exit 0
fi
if [ "$STRAY_ONLY" = 1 ]; then
  check_no_stray_libs "$(unzip -Z1 "$APK" | { grep '^lib/' || true; })"
  echo "== stray-library check passed (--stray-libs-only: no other release check ran) =="
  exit 0
fi

: "${ANDROID_HOME:?set ANDROID_HOME}"
build_tools="$(android_version android-buildTools)"
aapt2="$ANDROID_HOME/build-tools/$build_tools/aapt2"
apksigner="$ANDROID_HOME/build-tools/$build_tools/apksigner"
[ -n "$build_tools" ] && [ -x "$aapt2" ] && [ -x "$apksigner" ] ||
  fail "no aapt2 or apksigner for build-tools '$build_tools' (ui/android/gradle/libs.versions.toml) under $ANDROID_HOME/build-tools"
if [ "$CERT_ONLY" = 1 ]; then
  # scripts/release-check-test.sh: the certificate rules alone, on small signed and unsigned APKs.
  check_certificate
  echo "== certificate check passed (--certificate-only: no other release check ran) =="
  exit 0
fi
: "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
llvm="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
nm="$llvm/llvm-nm"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "== release-check: $APK (ABI $ABI) =="

# --- the libraries and the ABI ---
echo "== the libraries: the four, for $ABI only =="
# Not `grep -q` after unzip: it exits at the first match, and unzip's SIGPIPE fails the pipeline.
libs="$(unzip -Z1 "$APK" | { grep '^lib/' || true; } | sort)"
want="$(printf 'lib/%s/%s\n' "$ABI" libpidroid_codemode.so "$ABI" libpidroid_convert.so "$ABI" libpidroid_core.so "$ABI" libpidroid_runtime.so)"
# Flutter's own libraries (libflutter.so, libapp.so) sit beside ours, for the same ABI.
others="$(grep -v "^lib/$ABI/" <<<"$libs" || true)"
check_no_stray_libs "$libs"
[ -z "$others" ] || fail "libraries for another ABI than $ABI: $(tr '\n' ' ' <<<"$others")"
for l in $want; do
  grep -qxF "$l" <<<"$libs" || fail "$l is missing"
done
for l in $want; do
  unzip -p "$APK" "$l" >"$WORK/rel-$(basename "$l")"
done
so="$WORK/rel-libpidroid_core.so" conv="$WORK/rel-libpidroid_convert.so"
cm="$WORK/rel-libpidroid_codemode.so" rtl="$WORK/rel-libpidroid_runtime.so"
echo "$(wc -l <<<"$libs") libraries, all lib/$ABI"

# --- the base archive and loose bytecode ---
check_no_loose_bytecode "$(unzip -Z1 "$APK")"
check_base_archive "$so"

# --- the third-party notices ---
# Generated during the build (scripts/gen-notices.mjs), so checked in the APK itself.
echo "== the third-party notices =="
unzip -p "$APK" assets/flutter_assets/assets/notices/third_party.txt >"$WORK/notices.txt" || fail "the APK has no third-party notices"
n="$(grep -c '^%%PIDROID-PACKAGE%% ' "$WORK/notices.txt" || true)"
[ "$n" -gt 100 ] || fail "the third-party notices list only $n packages"
echo "$n packages"
unzip -p "$APK" assets/flutter_assets/assets/about/known-limits.md | cmp -s - "$ROOT/docs/release/known-limits.md" ||
  fail "the APK's known limits are not docs/release/known-limits.md"

# --- the manifest ---
echo "== the merged release manifest =="
manifest="$("$aapt2" dump xmltree --file AndroidManifest.xml "$APK")" || fail "aapt2 could not read $APK's manifest"
# `grep -c` prints 0 (and exits 1) when nothing matches: always a number. `aapt2 xmltree` puts an
# attribute's value and its `Raw:` on one line, so it counts one per element.
count() { grep -c -F -- "$2" <<<"$1" || true; }
[ "$(count "$manifest" ':debuggable(0x0101000f)=true')" = 0 ] || fail "the release manifest is debuggable"
# WRITE_CALENDAR is the debug seeder's only (CalendarSeeder, Phase 6b P20); the release reads.
for bad in pidroid-debug SelfTestActivity TestDocumentsProvider android.permission.WRITE_CALENDAR; do
  [ "$(count "$manifest" "$bad")" = 0 ] || fail "the release manifest names $bad"
done
[ "$(count "$manifest" android.permission.READ_CALENDAR)" = 1 ] || fail "the release manifest does not name READ_CALENDAR exactly once"
package="$(sed -n 's/^ *A: package="\([^"]*\)".*/\1/p' <<<"$manifest")"
[ "$package" = app.pidroid ] || fail "the package is '$package', not app.pidroid"
# The exported components (class D): an explicit exported=true, or (defensively) an intent
# filter with no exported attribute.
EXPORTED_JS='
  const lines = require("fs").readFileSync(0, "utf8").split("\n");
  const kinds = new Set(["activity", "activity-alias", "service", "receiver", "provider"]);
  const out = [];
  let cur = null;
  const flush = () => { if (cur && (cur.exported === true || (cur.exported === undefined && cur.filter))) out.push(cur.name); };
  for (const line of lines) {
    const indent = line.search(/\S/);
    const e = /^\s*E: ([\w-]+)/.exec(line);
    if (e) {
      if (cur && indent <= cur.indent) { flush(); cur = null; }
      if (kinds.has(e[1])) cur = { indent, name: undefined, exported: undefined, filter: false };
      else if (cur && e[1] === "intent-filter") cur.filter = true;
      continue;
    }
    if (!cur) continue;
    const a = /^\s*A: http:\/\/schemas\.android\.com\/apk\/res\/android:(\w+)\(0x[0-9a-f]+\)=(.*)$/.exec(line);
    if (!a || indent !== cur.indent + 2) continue;
    if (a[1] === "name") cur.name = /^"([^"]*)"/.exec(a[2])?.[1];
    if (a[1] === "exported") cur.exported = a[2].startsWith("true") || a[2].startsWith("0xffffffff");
  }
  flush();
  console.log(out.join("\n"));'
exported="$(node -e "$EXPORTED_JS" <<<"$manifest")"
if [ "$exported" != "$(printf 'app.pidroid.MainActivity\napp.pidroid.signin.SignInReturnActivity')" ]; then
  echo "exported: $(tr '\n' ' ' <<<"$exported")" >&2
  fail "the release manifest exports components other than exactly .MainActivity and .signin.SignInReturnActivity"
fi
# The Anytype bridge (Anytype phase Decision 15, carry d): the client's `<queries>` entry is the
# release manifest's only BIND, and nothing exports the approval action.
n="$(count "$manifest" io.anytype.apibridge.BIND)"
[ "$n" = 1 ] || fail "the release manifest names io.anytype.apibridge.BIND $n times, not once"
n="$(count "$manifest" io.anytype.apibridge.APPROVE)"
[ "$n" = 0 ] || fail "the release manifest names io.anytype.apibridge.APPROVE $n times"
echo "package app.pidroid; exported: MainActivity, SignInReturnActivity; Anytype BIND 1, APPROVE 0"

# --- the core library ---
echo "== libpidroid_core.so: no test hooks, no converter, codemode VM or JS engine =="
syms="$("$nm" -D --defined-only "$so")"
# The positive check proves llvm-nm read the exports at all.
grep Java_app_pidroid_core_Native_init <<<"$syms" >/dev/null || fail "llvm-nm read no Java_app_pidroid_core_Native_init in $so"
for entry in Java_app_pidroid_debug_ Java_app_pidroid_convert_ Java_app_pidroid_codemode_ Java_app_pidroid_runtime_ Java_app_pidroid_trusted_; do
  if grep "$entry" <<<"$syms"; then fail "the release libpidroid_core.so exports $entry*"; fi
done
check_journey_hooks "$so"
# Untrusted content is converted only in the isolated converter's library (plan 2a Task 5), by
# the crates' strings (panic locations).
if grep -a -q -E '(html2text|image|zune-jpeg|zune-core|png|image-webp|gif|fdeflate)-[0-9]+\.[0-9]+\.[0-9]+/src|oxc_[a-z_]+-[0-9.]+/src' "$so"; then
  fail "the release libpidroid_core.so contains html2text, an image decoder or oxc"
fi
if grep -a -q -E 'codemode/src/(vm|child|alloc)\.rs|\(function \(bridge,' "$so"; then
  fail "the release libpidroid_core.so contains codemode's VM, serve loop or prelude"
fi
"$nm" -D --defined-only "$conv" | grep Java_app_pidroid_convert_ConvertNative_run >/dev/null || fail "no converter entry in $conv"
grep -a -q -E 'zune-jpeg-[0-9]+\.[0-9]+\.[0-9]+/src' "$conv" || fail "no zune-jpeg in $conv: the decoder check reads nothing"
grep -a -q -E 'oxc_parser-[0-9]+\.[0-9]+\.[0-9]+/src' "$conv" || fail "no oxc_parser in $conv: the decoder check reads nothing"
check_rolldown_isolation "$so" "$conv"
# The JS engine runs only in the isolated RuntimeService (Phase 4 Task 12): no rquickjs in the
# core; the runtime's own library has it (so the grep reads something).
if grep -a -q rquickjs "$so"; then fail "the release libpidroid_core.so contains rquickjs"; fi
grep -a -c rquickjs "$rtl" >/dev/null || fail "no rquickjs in $rtl: the JS-engine check reads nothing"
# The debug APK's Anytype test pin is read only by a test-hooks core (Anytype preflight F12).
if grep -a -q anytypeTestPin "$so"; then fail "the release libpidroid_core.so contains anytypeTestPin"; fi
# Sign-in identity (W5, Decision 17, F17): the mock's client id never ships; ChatGPT is compiled
# out unless the build set its client id (`cfg(pidroid_siwc)`).
if [ "${PIDROID_OPENAI_SIWC_CLIENT_ID:-}" = pidroid-test-client ]; then
  fail "PIDROID_OPENAI_SIWC_CLIENT_ID is the mock's pidroid-test-client"
fi
if grep -a -q -F pidroid-test-client "$so"; then fail "the release libpidroid_core.so contains pidroid-test-client"; fi
if [ -z "${PIDROID_OPENAI_SIWC_CLIENT_ID:-}" ]; then
  for s in dynamic_agent_client 'Sign in with ChatGPT'; do
    if grep -a -q -F "$s" "$so"; then
      fail "the release libpidroid_core.so contains '$s' while PIDROID_OPENAI_SIWC_CLIENT_ID is unset"
    fi
  done
  echo "sign-in: no ChatGPT method (PIDROID_OPENAI_SIWC_CLIENT_ID unset)"
else
  grep -a -q -F 'Sign in with ChatGPT' "$so" || fail "PIDROID_OPENAI_SIWC_CLIENT_ID is set but the release core has no ChatGPT method"
  echo "sign-in: ChatGPT with the build's client id (record the acceptance, Decision 17)"
fi

# --- codemode's and the runtime's libraries ---
echo "== libpidroid_codemode.so and libpidroid_runtime.so: their own code only =="
"$nm" -D --defined-only "$cm" | grep Java_app_pidroid_codemode_CodemodeNative_serve >/dev/null || fail "no codemode entry in $cm"
grep -a -q -F '(function (bridge,' "$cm" || fail "no codemode prelude in $cm: the prelude check reads nothing"
"$nm" -D --defined-only "$rtl" | grep Java_app_pidroid_runtime_RuntimeNative_serve >/dev/null || fail "no runtime entry in $rtl"
"$nm" -D --defined-only "$rtl" | grep Java_app_pidroid_trusted_TrustedNative_serve >/dev/null || fail "no trusted entry in $rtl"
for lib in "$cm" "$rtl"; do
  if grep -a -q 'pidroid-core/src/' "$lib"; then
    fail "a codemode or runtime library contains pidroid-core ($lib)"
  fi
done
# The hostile modes' case names (`pidroid-runtime hostile <case>`, runtime/src/child.rs): desktop
# test hooks only (Phase 4 preflight F9).
hostile='stall-mid-frame|eof-mid-frame|oversize-frame|reused-id|request-with-buffers'
if grep -a -q -E "$hostile" "$rtl"; then
  fail "the release libpidroid_runtime.so has the test hooks' hostile mode"
fi

check_trusted_bundle "$rtl"

# --- symbols ---
echo "== the release libraries are stripped =="
has_symtab() { "$llvm/llvm-readelf" -S "$1" | grep -E '[.]symtab' >/dev/null; }
for lib in "$so" "$conv" "$cm" "$rtl"; do
  if has_symtab "$lib"; then fail "a release library keeps its symbol table ($lib)"; fi
done

# --- the signature ---
check_certificate

echo "== release-check passed =="
echo "SHA-256 $(sha256sum "$APK" | cut -d' ' -f1)  $(basename "$APK")"
