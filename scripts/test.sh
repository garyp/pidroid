#!/usr/bin/env bash
# The single test entry point: every task's verification step runs this.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Test builds without debug info or incremental caches: with them, core/target/debug grew past
# 30 GB (one ~270 MB binary per test target and feature set, plus stale copies) and filled the
# disk; without them a full run leaves it at about 4 GB.
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"

echo "== runtime-js =="
cd "$ROOT/runtime-js"
npm ci
# The JS build is the `pidroid-bundle` CLI (core/bundle, Rolldown); build it first (the npm build would build it
# on first use, but a failure here names the crate).
(cd "$ROOT/core" && cargo build -p pidroid-bundle --features build --release)
# Build first: the docs built-in imports dist/skills.json (typecheck), and the tests read dist/.
npm run build
npm run build:conformance
# The Android library builds (scripts/build-android-libs.sh) skip their own JS build when this is set.
export PIDROID_JS_BUILT=1
npm run typecheck
npm test
npm run intl-audit

echo "== core: format =="
cd "$ROOT/core"
cargo fmt --all --check
# `cargo fmt` finds modules by their `mod` items, and those inside a macro call are not items to
# it: the `frb_hidden!` modules of pidroid-core (lib.rs, ui/mod.rs) are checked here, each file
# directly (rustfmt follows their own `mod` items; Anytype phase carry k, Phase 4b G4). The
# generated builtin_table.rs is `#[rustfmt::skip]`: its generator keeps its layout.
frb_hidden_files() {
  local dir="$1" root="$1/lib.rs" mod
  [ -f "$root" ] || root="$dir/mod.rs"
  for mod in $(awk '/^frb_hidden! \{/ { inside = 1; next } inside && /^\}/ { inside = 0 } inside' "$root" |
    grep -oE 'mod [a-z_0-9]+;' | awk '{ print $2 }' | tr -d ';'); do
    if [ -f "$dir/$mod.rs" ]; then echo "$dir/$mod.rs"; elif [ -f "$dir/$mod/mod.rs" ]; then echo "$dir/$mod/mod.rs"; else
      echo "FAIL: no file for frb_hidden module $mod in $dir" >&2
      return 1
    fi
  done
}
core_src="$ROOT/core/pidroid-core/src"
hidden="$(frb_hidden_files "$core_src")" && hidden_ui="$(frb_hidden_files "$core_src/ui")" || exit 1
if [ "$(wc -l <<<"$hidden")" -lt 30 ] || [ "$(wc -l <<<"$hidden_ui")" -lt 5 ]; then
  echo "FAIL: found only $(wc -l <<<"$hidden") + $(wc -l <<<"$hidden_ui") frb_hidden module files: the rustfmt check reads too little" >&2
  exit 1
fi
edition="$(sed -n 's/^edition = "\([0-9]*\)"/\1/p' "$ROOT/core/Cargo.toml")"
# shellcheck disable=SC2086
rustfmt --check --edition "$edition" $hidden $hidden_ui

if ! cargo nextest --version >/dev/null 2>&1; then
  echo "FAIL: cargo-nextest is missing: cargo install cargo-nextest --version 0.9.152 --locked" >&2
  exit 1
fi
if ! cargo deny --version >/dev/null 2>&1; then
  echo "FAIL: cargo-deny is missing: cargo install cargo-deny --version 0.22.3 --locked" >&2
  exit 1
fi

# Supply-chain audits. A finding always fails the run. When the advisory database cannot be fetched
# (no network), the audit warns and goes on, unless PIDROID_REQUIRE_AUDIT=1 (the phase-end run).
audit_unreachable() {
  echo "WARNING: $1 could not reach its database; not checked" >&2
  if [ "${PIDROID_REQUIRE_AUDIT:-0}" = "1" ]; then
    echo "FAIL: PIDROID_REQUIRE_AUDIT=1 and $1 was not checked" >&2
    exit 1
  fi
}

echo "== supply chain: cargo deny =="
# core/deny.toml: advisories (yanked crates fail), bans and sources; licenses are not checked.
# The fetch is a separate step so that "no network" is told apart from a finding.
if cargo deny fetch db; then
  cargo deny --offline check advisories bans sources
else
  audit_unreachable "cargo deny"
fi

echo "== supply chain: npm audit =="
# npm has no ignore list: findings listed in NPM_AUDIT_IGNORE (GHSA id, reason, review date) are
# filtered out; any other high or critical advisory fails.
npm_audit_json="$(mktemp)"
(cd "$ROOT/runtime-js" && npm audit --omit=dev --audit-level=high --json >"$npm_audit_json" 2>/dev/null) || true
NPM_AUDIT_IGNORE='{
  "GHSA-mrhx-c7xc-m3w5": "zod 3.x (fixed only in 4.6.6) comes in through @a2ui/web_core 0.17.0 and @a2ui/agent 0.3.0, both latest, which pin zod ^3 (@a2ui/agent through @a2ui/web_core); no fix exists. It exhausts memory on oversized constrained collections, bounded by the JS heap limits of the isolated child (Rust is the boundary). Review at the end of Phase 7 (triaged 2026-12-07; rechecked 2026-12-10: still no fixed path)."
}' node - "$npm_audit_json" <<'JS'
const fs = require("fs");
const report = JSON.parse(fs.readFileSync(process.argv[2], "utf8") || "{}");
if (!report.vulnerabilities) {
  console.error("WARNING: npm audit could not reach its database; not checked");
  if (process.env.PIDROID_REQUIRE_AUDIT === "1") {
    console.error("FAIL: PIDROID_REQUIRE_AUDIT=1 and npm audit was not checked");
    process.exit(1);
  }
  process.exit(0);
}
const ignore = JSON.parse(process.env.NPM_AUDIT_IGNORE);
const failing = [];
for (const [name, v] of Object.entries(report.vulnerabilities)) {
  if (v.severity !== "high" && v.severity !== "critical") continue;
  for (const via of v.via) {
    if (typeof via === "string") continue;
    const id = String(via.url || "").split("/").pop();
    if (ignore[id]) console.log(`ignored ${id} (${name}): ${ignore[id]}`);
    else failing.push(`${name}: ${via.title} ${via.url}`);
  }
}
if (failing.length) {
  console.error("FAIL: npm audit found high or critical advisories:\n  " + [...new Set(failing)].join("\n  "));
  process.exit(1);
}
JS
rm -f "$npm_audit_json"

echo "== core: no test hooks =="
# pidroid-core's codemode and sandbox tests run the `pidroid-codemode` and `pidroid-runtime` binaries,
# other packages', which `cargo nextest run -p pidroid-core` does not build: build them first, so
# they are never missing or stale (F10).
cargo build -p pidroid-codemode --bins
# F9: the sandbox child as it ships, without test hooks: it has no hostile mode, and a job still
# runs in it (`job_runs_in_child`). Every later pass uses the test-hooks child built after it.
cargo build -p pidroid-runtime --bins
if grep -a -q -E 'stall-mid-frame|oversize-frame|request-with-buffers' target/debug/pidroid-runtime; then
  echo "FAIL: pidroid-runtime built without test hooks has the hostile mode" >&2
  exit 1
fi
cargo nextest run -p pidroid-core --features test-hooks --test sandbox_process job_runs_in_child
cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks
# The lib's unit tests only, which include the one test of the no-hooks build
# (`agent::tests::origin_rewrite_refused_without_test_hooks`: origin rewrites are refused). Every
# integration test has the same assertions in the test-hooks pass below, so repeating them here
# only cost time. This pass still compiles the `not(test-hooks)` code paths.
cargo nextest run -p pidroid-core --lib

echo "== core: workspace with test hooks =="
# nextest runs each test in its own process, so tests of different binaries overlap; the few that
# assert tight wall-clock bounds run one at a time (core/.config/nextest.toml).
# A real-tree test (runtime-js/dist/base, built above) that would skip is a failure in this pass too.
PIDROID_REQUIRE_REAL_TREE=1 cargo nextest run --workspace --features pidroid-core/test-hooks
# The JS build crate: its `build` feature (Rolldown) is off in the workspace pass. After the npm build
# above, so the real tree and the generated files it imports exist; a skipped test is a failure here.
PIDROID_REQUIRE_REAL_TREE=1 cargo nextest run -p pidroid-bundle --features build
# nextest does not run doctests.
cargo test --workspace --doc --features pidroid-core/test-hooks

echo "== core: agent and adversarial suites on the remote runtime =="
# The device and the CLI run the agent's runtime in a `pidroid-runtime` child (RemoteFactory,
# Phase 4 Task 12); the pass above boots most agent tests in process (tests/common `factory()`).
# These suites run again with each runtime in a child (the test-hooks `pidroid-runtime` built
# above), so the shipped path has the same agent-level and adversarial evidence (final review I1).
# Every runtime-facing adversarial suite joins this pass (Phase 4b preflight G12). Only the pure
# frame proptests (`adversarial_boundary`'s Parts A and B and its converter and codemode frames,
# which build their own child over test pipes) do not depend on it.
PIDROID_TEST_RUNTIME=remote cargo nextest run -p pidroid-core --features test-hooks \
  --test turn --test agent_lifecycle --test retry --test ext_propose \
  --test adversarial_exfil --test adversarial_approvals --test adversarial_mcp --test adversarial_spend \
  --test adversarial_oauth --test adversarial_boundary --test adversarial_egress \
  --test adversarial_persist --test adversarial_secrets

# Every test target and feature set leaves a ~100-300 MB executable in debug/deps, and a changed
# source leaves the old-hash copy behind. Delete the test executables no pass of this run used: only
# files named like a test binary of this workspace (never a bin's own copy, rlib, rmeta or .so), only
# in debug/deps, and only when neither modified nor read for an hour, so a checkout sharing this
# target dir keeps what it just built or reused (access times can be off on a noatime mount, where
# only the modification time protects a binary). Any failure here skips the cleanup; it never fails
# the run.
(cd "$ROOT/core" && node - <<'JS'
const { execFileSync } = require("child_process");
const fs = require("fs");
const path = require("path");
const run = (...cmd) =>
  JSON.parse(execFileSync(cmd[0], cmd.slice(1), { encoding: "utf8", maxBuffer: 1 << 28 }));
try {
  const meta = run("cargo", "metadata", "--format-version", "1", "--no-deps");
  const deps = fs.realpathSync(path.join(meta.target_directory, "debug", "deps"));
  const bins = new Set(
    meta.packages.flatMap((p) => p.targets.filter((t) => t.kind.includes("bin")).map((t) => t.name.replace(/-/g, "_"))),
  );
  const used = new Set();
  for (const extra of [["--workspace", "--features", "pidroid-core/test-hooks"], ["-p", "pidroid-core", "--lib"]]) {
    const list = run("cargo", "nextest", "list", ...extra, "--message-format", "json");
    for (const s of Object.values(list["rust-suites"])) used.add(path.basename(fs.realpathSync(s["binary-path"])));
  }
  const names = new Set([...used].map((u) => u.slice(0, u.lastIndexOf("-"))).filter((n) => !bins.has(n)));
  let freed = 0;
  for (const f of fs.readdirSync(deps)) {
    const i = f.lastIndexOf("-");
    if (used.has(f) || !names.has(f.slice(0, i)) || f.length - i - 1 !== 16) continue;
    const file = path.join(deps, f);
    try {
      const st = fs.statSync(file);
      if (!st.isFile() || !(st.mode & 0o100) || Date.now() - Math.max(st.mtimeMs, st.atimeMs) < 3600e3) continue;
      fs.rmSync(file);
      freed += st.size;
      fs.rmSync(file + ".d", { force: true });
    } catch {}
  }
  console.log(`== stale test binaries removed: ${Math.floor(freed / 2 ** 20)} MB freed ==`);
} catch (e) {
  console.log(`== stale test binary cleanup skipped: ${e.message.split("\n")[0]} ==`);
}
JS
) || echo "== stale test binary cleanup skipped =="

if command -v flutter >/dev/null; then
  for tool in flutter_rust_bridge_codegen cargo-expand; do
    if ! command -v "$tool" >/dev/null; then
      echo "FAIL: Flutter is installed but $tool is missing: run scripts/install-flutter.sh" >&2
      exit 1
    fi
  done
  echo "== ui: format, analyze, test =="
  cd "$ROOT/ui"
  flutter pub get
  # Every Dart file outside the generated output (frb's lib/src/rust, Pigeon's host_api.g.dart).
  find lib test integration_test pigeons -name '*.dart' -not -path 'lib/src/rust/*' -not -name '*.g.dart' -print0 |
    xargs -0 dart format --output=none --set-exit-if-changed
  flutter analyze
  flutter test

  echo "== ui: the frb output is fresh =="
  # Hashes, not `git diff`: the check must not depend on what is staged (R4).
  frb_hash() {
    (cd "$ROOT" && find ui/lib/src/rust core/pidroid-core/src/frb_generated.rs -type f -print0 |
      sort -z | xargs -0 sha256sum)
  }
  before="$(frb_hash)"
  flutter_rust_bridge_codegen generate
  if [ "$(frb_hash)" != "$before" ]; then
    echo "FAIL: flutter_rust_bridge_codegen generate changed its output: commit the regenerated files" >&2
    exit 1
  fi

  echo "== ui: the Pigeon output is fresh =="
  pigeon_hash() {
    (cd "$ROOT" && sha256sum ui/lib/src/host_api.g.dart ui/android/app/src/main/java/app/pidroid/HostApi.g.kt)
  }
  before="$(pigeon_hash)"
  (cd "$ROOT/ui" && dart run pigeon --input pigeons/host.dart)
  if [ "$(pigeon_hash)" != "$before" ]; then
    echo "FAIL: pigeon changed its output (pigeons/host.dart): commit the regenerated files" >&2
    exit 1
  fi
else
  echo "SKIPPED: Flutter (run scripts/install-flutter.sh)" >&2
fi

if [ -n "${ANDROID_HOME:-}" ] && [ -n "${ANDROID_NDK_HOME:-}" ]; then
  # Builds the Rust core for x86_64 in both feature sets (debug: test-hooks; release: none)
  # through scripts/build-android-libs.sh; arm64 is built by the default-ABI APK builds (Q14).
  echo "== android: unit tests and both APKs (x86_64) =="
  if ! command -v flutter >/dev/null; then
    echo "FAIL: the Android build needs Flutter: run scripts/install-flutter.sh" >&2
    exit 1
  fi
  # The Flutter Gradle plugin loader reads ui/.flutter-plugins-dependencies (C10).
  (cd "$ROOT/ui" && flutter pub get)
  # The release build compiles GeneratedPluginRegistrant, which `pub get` writes with the
  # dev-dependency plugins (integration_test) that release builds leave off the classpath; this
  # rewrites it without them. The debug APK then registers no integration_test plugin, which
  # only the `ui` test build uses (scripts/emulator-selftest.sh runs `pub get` again).
  # Flutter's Android migrators may rewrite tracked files in ui/android (Task 10 found
  # gradle.properties edited): the committed state must be what they leave. Compared before and
  # after, so edits not yet committed do not fail the run.
  android_diff() { git -C "$ROOT" diff -- ui/android | sha256sum; }
  before_android="$(android_diff)"
  (cd "$ROOT/ui" && flutter build apk --release --config-only)
  if [ "$(android_diff)" != "$before_android" ]; then
    git -C "$ROOT" diff --stat -- ui/android >&2
    echo "FAIL: flutter build apk --config-only changed tracked files in ui/android: commit what it wants or pin the setting" >&2
    exit 1
  fi
  # The Anytype bridge client is built locally once (not on Maven); tests run via a plain anytype-client.sh.
  "$ROOT/scripts/anytype-client.sh" --if-missing --skip-tests
  # The About page's bundled files are current: the third-party notices (Rust, npm and the api-bridge-client license
  # the line above keeps) and the copy of docs/release/known-limits.md (Phase 4b Task 2, G3, G21).
  echo "== android: the About page's notices and known limits are current =="
  node "$ROOT/scripts/gen-notices.mjs" --check
  cd "$ROOT/ui/android"
  ./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 \
    :app:testDebugUnitTest :app:assembleDebug :app:assembleRelease
  # The second kind of unit test (ui/android/TESTING.md): src/testRobolectric, run on its own so the plain tests
  # above never have Robolectric on their classpath. It builds no APK.
  echo "== android: Robolectric unit tests =="
  ./gradlew -Ppidroid.abis=x86_64 -Ppidroid.robolectric :app:testDebugUnitTest
  # F18: the one release APK name this run's signing state gives (app/build.gradle.kts
  # `releaseSigning`): `app-release.apk` when a key is configured (the PIDROID_KEY* variables, or
  # ui/android/keystore.properties; Gradle refuses a partial set), else `app-release-unsigned.apk`. The other name must not
  # exist, so a stale APK is never the one checked.
  if [ -n "${PIDROID_KEYSTORE:-}${PIDROID_KEYSTORE_PASSWORD:-}${PIDROID_KEY_ALIAS:-}${PIDROID_KEY_PASSWORD:-}" ] ||
     [ -f "$ROOT/ui/android/keystore.properties" ]; then
    release_apk=app/build/outputs/apk/release/app-release.apk
    stale_apk=app/build/outputs/apk/release/app-release-unsigned.apk
  else
    release_apk=app/build/outputs/apk/release/app-release-unsigned.apk
    stale_apk=app/build/outputs/apk/release/app-release.apk
  fi
  debug_apk=app/build/outputs/apk/debug/app-debug.apk
  if [ ! -s "$release_apk" ]; then
    echo "FAIL: the release build gave no $release_apk" >&2
    exit 1
  fi
  if [ -e "$stale_apk" ]; then
    echo "FAIL: $stale_apk exists beside $release_apk (a build with the other signing state): delete it and run again" >&2
    exit 1
  fi
  # Gradle's own record of the APK it just wrote.
  listed="$(node -e 'const m = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")); console.log(m.elements.map((e) => e.outputFile).join(" "))' app/build/outputs/apk/release/output-metadata.json)"
  if [ "$listed" != "$(basename "$release_apk")" ]; then
    echo "FAIL: the release build's output-metadata.json lists '$listed', not $(basename "$release_apk")" >&2
    exit 1
  fi

  # The release checks (manifest, libraries, ABI, certificate; Phase 4b Task 1, preflight R1),
  # with the debug APK as their positive control (G9). The owner runs the same script on the
  # exact arm64 file to publish (docs/release/checklist.md).
  "$ROOT/scripts/release-check.sh" --abi x86_64 --control "$debug_apk" "$release_apk"
  # Its certificate rules on small signed and unsigned APKs (throwaway keys, removed on exit).
  "$ROOT/scripts/release-check-test.sh" "$debug_apk"

  so="$(mktemp)"
  rtl="$(mktemp)"
  trap 'rm -f "$so" "$rtl"' EXIT
  unzip -p "$release_apk" lib/x86_64/libpidroid_core.so >"$so"
  unzip -p "$release_apk" lib/x86_64/libpidroid_runtime.so >"$rtl"
  # Phase 4 Task 12 (preflight F16): the agent's runtime runs in the isolated RuntimeService, so
  # the release libpidroid_core.so has no agent bundle (release-check.sh checks rquickjs). Checked
  # by byte patterns of the bundle's bytecode (the entry and its largest chunk), never by a
  # chunk's name, which the core keeps to resolve the child's imports. Positive control: each
  # pattern is in the release libpidroid_runtime.so. Here, not in release-check.sh: it needs the
  # build's own bytecode.
  echo "== android: the release core has no agent bundle =="
  # The bytecode build.rs compiled for the Android builds just made (the same bytes on any target).
  qbc_dir="$(dirname "$(ls -t "$ROOT"/core/target/x86_64-linux-android/release/build/pidroid-runtime-*/out/agent.qbc | head -n 1)")"
  chunk_qbc="$(ls -S "$qbc_dir"/agent/chunks/*.qbc | head -n 1)"
  node - "$so" "$rtl" "$qbc_dir/agent.qbc" "$chunk_qbc" <<'JS'
const fs = require("fs");
const [core, runtime, ...bytecode] = process.argv.slice(2).map((f) => fs.readFileSync(f));
let checked = 0;
for (const [i, bc] of bytecode.entries()) {
  // Seven 64-byte windows spread over the bytecode.
  for (let k = 1; k < 8; k++) {
    const at = Math.floor((bc.length * k) / 8);
    const pattern = bc.subarray(at, at + 64);
    if (runtime.indexOf(pattern) < 0) {
      console.error(`FAIL: bytecode ${i} at ${at} is not in libpidroid_runtime.so: the check finds nothing`);
      process.exit(1);
    }
    if (core.indexOf(pattern) >= 0) {
      console.error(`FAIL: the release libpidroid_core.so contains the agent bundle (bytecode ${i} at ${at})`);
      process.exit(1);
    }
    checked++;
  }
}
console.log(`the release core holds none of ${checked} bundle patterns`);
JS
  # The release core's own feature set (cargo resolves it for `-p pidroid-core` alone, as
  # scripts/build-android-libs.sh builds it) has no `engine` and no rquickjs; the debug core's has.
  core_tree() {
    (cd "$ROOT/core" && cargo tree -p pidroid-core "$@" --target x86_64-linux-android -e normal --prefix none -f '{p} [{f}]')
  }
  release_tree="$(core_tree)"
  if grep -E '^pidroid-runtime .*engine|^rquickjs' <<<"$release_tree"; then
    echo "FAIL: the release core's feature set has pidroid-runtime's engine or rquickjs" >&2
    exit 1
  fi
  core_tree --features test-hooks | grep -E '^pidroid-runtime .*engine' >/dev/null
  # Only the seam names the bridge client in the shared sources (preflight F2).
  echo "== android: only LibraryAnytypePort.kt names the Anytype library =="
  # grep exits 1 when nothing matches (then the comparison below fails loudly), 2 on an error.
  named="$(cd "$ROOT/ui/android/app" && { grep -rl 'io\.anytype' src/main || [ $? -eq 1 ]; } | sort)" || {
    echo "FAIL: could not search ui/android/app/src/main for io.anytype" >&2
    exit 1
  }
  if [ "$named" != src/main/java/app/pidroid/anytype/LibraryAnytypePort.kt ]; then
    printf '%s\n' "$named" >&2
    echo "FAIL: src/main files other than LibraryAnytypePort.kt name io.anytype (or it does not)" >&2
    exit 1
  fi
  echo "== all steps passed =="
else
  echo "SKIPPED: Android build (ANDROID_HOME or ANDROID_NDK_HOME unset); jni/ not compiled" >&2
  echo "SKIPPED: gen-notices --check (the About page's notices; it needs the Android section's anytype-client.sh)" >&2
  echo "== all non-Android steps passed; Android SKIPPED =="
fi
