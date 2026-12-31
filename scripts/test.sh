#!/usr/bin/env bash
# The single test entry point: every task's verification step runs this.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$ROOT/scripts/android-env.sh"
# Test builds without debug info or incremental caches: with them, core/target/debug grew past
# 30 GB (one ~270 MB binary per test target and feature set, plus stale copies) and filled the
# disk. Stripping symbols as well keeps it near 13 GB; unstripped it reaches about 22 GB.
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export CARGO_PROFILE_DEV_STRIP="${CARGO_PROFILE_DEV_STRIP:-symbols}"

# Sections, in run order. Each sets its own working directory and needs only files that the sections before it
# leave on disk, so a run can start at any of them.
SECTIONS="runtime-js format deny npm-audit no-hooks workspace remote cleanup ui android"
usage() {
  cat <<EOF
usage: scripts/test.sh [--from SECTION | --only SECTION,...] [--skip-flutter] [--skip-android] [--quick] [--partition K/N]
  --from SECTION   skip the sections before SECTION (a rerun after a fix); one of:
                   $SECTIONS
  --only LIST      run only these comma-separated sections (CI runs one cheap section)
  --skip-flutter   do not run the ui and android sections (also PIDROID_SKIP_FLUTTER=1)
  --skip-android   do not run the android section (also PIDROID_SKIP_ANDROID=1)
  --quick          workspace section: nextest profile `quick` (no pidroid-core or pidroid-cli integration
                   tests) and no Rolldown or doctest pass; PR CI runs this
  --partition K/N  workspace and remote sections: run part K of N of their nextest tests (hash partitions);
                   the workspace section's Rolldown and doctest passes run in part 1 only. full.yml runs one
                   part per job
Without a skip flag, a missing Flutter or Android toolchain fails the run.
PIDROID_MIN_FREE_GB (default 25) is the disk space a run needs, counting what core/target/debug already holds; 0 skips the check.
EOF
}
FROM="${PIDROID_TEST_FROM:-}"
ONLY=""
SKIP_FLUTTER="${PIDROID_SKIP_FLUTTER:-0}"
SKIP_ANDROID="${PIDROID_SKIP_ANDROID:-0}"
QUICK=0
PARTITION=""
while [ $# -gt 0 ]; do
  case "$1" in
    --from) FROM="${2:?--from needs a section name}"; shift 2 ;;
    --from=*) FROM="${1#--from=}"; shift ;;
    --only) ONLY="${2:?--only needs section names}"; shift 2 ;;
    --only=*) ONLY="${1#--only=}"; shift ;;
    --skip-flutter) SKIP_FLUTTER=1; shift ;;
    --skip-android) SKIP_ANDROID=1; shift ;;
    --quick) QUICK=1; shift ;;
    --partition) PARTITION="${2:?--partition needs K/N}"; shift 2 ;;
    --partition=*) PARTITION="${1#--partition=}"; shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "FAIL: unknown argument $1" >&2; usage >&2; exit 2 ;;
  esac
done
# The Android build goes through Flutter, so skipping Flutter skips it too.
if [ "$SKIP_FLUTTER" = "1" ]; then SKIP_ANDROID=1; fi
if [ -n "$FROM" ] && [[ " $SECTIONS " != *" $FROM "* ]]; then
  echo "FAIL: unknown section '$FROM'" >&2
  usage >&2
  exit 2
fi
if [ -n "$FROM" ] && [ -n "$ONLY" ]; then
  echo "FAIL: --from and --only do not go together" >&2
  exit 2
fi
for s in ${ONLY//,/ }; do
  if [[ " $SECTIONS " != *" $s "* ]]; then
    echo "FAIL: unknown section '$s'" >&2
    usage >&2
    exit 2
  fi
done
if [ -n "$PARTITION" ]; then
  if ! [[ "$PARTITION" =~ ^([1-9][0-9]*)/([1-9][0-9]*)$ ]] || [ "${BASH_REMATCH[1]}" -gt "${BASH_REMATCH[2]}" ]; then
    echo "FAIL: --partition takes K/N with 1 <= K <= N, not '$PARTITION'" >&2
    exit 2
  fi
fi
# Whether this run does the passes that are not split: no partition, or part 1.
first_part() {
  [ -z "$PARTITION" ] || [ "${PARTITION%%/*}" = 1 ]
}
# The nextest arguments of a split pass.
partition_args=()
if [ -n "$PARTITION" ]; then partition_args=(--partition "hash:$PARTITION"); fi
started=0
if [ -z "$FROM" ]; then started=1; fi
# Whether section $1 is in the --only list (every section when there is none).
selected() {
  [ -z "$ONLY" ] || [[ " ${ONLY//,/ } " == *" $1 "* ]]
}
# Succeeds, announcing the section, when section $1 should run; otherwise says it is skipped.
section() {
  if [ "$started" = 0 ] && [ "$1" = "$FROM" ]; then started=1; fi
  if ! selected "$1"; then
    return 1
  elif [ "$started" = 1 ]; then
    echo "== $1 =="
  else
    echo "== $1: skipped (--from $FROM) =="
    return 1
  fi
}
# A section that needs a toolchain the run does not have fails, unless its skip flag is given.
need_toolchain() {
  echo "FAIL: $1 is not available. Run `mise install` and run this script through mise (`mise exec -- scripts/test.sh`), or pass $2." >&2
  exit 1
}

# core/target/debug reaches about 22 GB; a run that starts without that much room fills the disk part-way.
# PIDROID_MIN_FREE_GB is the room a run needs beyond what core/target/debug already holds.
min_free_gb="${PIDROID_MIN_FREE_GB:-25}"
if [ "$min_free_gb" != 0 ]; then
  mkdir -p "$ROOT/core/target"
  # No core/target/debug yet (a clean checkout, or one just freed) counts as nothing built.
  built_gb="$( (du -sk "$ROOT/core/target/debug" 2>/dev/null || true) | awk '{ print int($1 / 1048576) }')"
  free_gb="$(df -Pk "$ROOT/core/target" | awk 'NR == 2 { print int($4 / 1048576) }')"
  if [ "$((free_gb + ${built_gb:-0}))" -lt "$min_free_gb" ]; then
    echo "FAIL: ${free_gb} GB free plus ${built_gb:-0} GB already built in core/target/debug is below the ${min_free_gb} GB a run needs: free disk space (docs/agent-memory/cloud-disk.md) or set PIDROID_MIN_FREE_GB" >&2
    exit 1
  fi
fi
# The Android library builds (scripts/build-android-libs.sh) skip their own JS build when this is set.
export PIDROID_JS_BUILT=1

if section runtime-js; then
  cd "$ROOT/runtime-js"
  npm ci
  # The JS build is the `pidroid-bundle` CLI (core/bundle, Rolldown); build it first (the npm build would build it
  # on first use, but a failure here names the crate).
  (cd "$ROOT/core" && cargo build -p pidroid-bundle --features build)
  # Build first: the tests read dist/ (the catalogs the core embeds, the agent and base bundles).
  npm run build
  npm run build:conformance
  # The prefilled bytecode cache, before any build of pidroid-core: its build.rs packs
  # runtime-js/dist/base-cache into the base archive, and `jsbuild::source::tests::prefilled_entry_is_seeded_and_hit`
  # needs it there. The host tool builds the base as the phone does (Rolldown and QuickJS in process).
  (cd "$ROOT/core" && cargo run -p pidroid-core --bin pidroid-prefill \
    --features convert-child,in-process-runtime -- "$ROOT/runtime-js/dist/base" "$ROOT/runtime-js/dist")
  npm run typecheck
  npm test
  npm run intl-audit
  node --test "$ROOT/scripts/base-archive.test.mjs"
fi

if section format; then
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
fi

cd "$ROOT/core"
if selected no-hooks || selected workspace || selected remote || selected cleanup; then
  if ! cargo nextest --version >/dev/null 2>&1; then
    echo "FAIL: cargo-nextest is missing: run `mise install`" >&2
    exit 1
  fi
fi
if selected deny && ! cargo deny --version >/dev/null 2>&1; then
  echo "FAIL: cargo-deny is missing: run `mise install`" >&2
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

if section deny; then
  # core/deny.toml: advisories (yanked crates fail), bans, sources and licenses.
  # The fetch is a separate step so that "no network" is told apart from a finding. `cargo fetch` brings in the crates of
  # every target (Android, Windows), which the offline check reads and a host build does not download.
  if cargo deny fetch db && cargo fetch --locked; then
    cargo deny --offline check advisories bans sources licenses
  else
    audit_unreachable "cargo deny"
  fi
fi

if section npm-audit; then
  # npm has no ignore list: findings listed in NPM_AUDIT_IGNORE (GHSA id, reason, review date) are
  # filtered out; any other high or critical advisory fails.
  npm_audit_json="$(mktemp)"
  (cd "$ROOT/runtime-js" && npm audit --omit=dev --audit-level=high --json >"$npm_audit_json" 2>/dev/null) || true
  NPM_AUDIT_IGNORE='{
  "GHSA-mrhx-c7xc-m3w5": "zod 3.x (fixed only in zod 4.6.6, whose fix is in zod 4 core; its zod/v3 code is unchanged) comes in through @a2ui/web_core and @a2ui/agent, which pin zod ^3 (web_core 0.19.1, agent 0.4.1). Unreachable here: it needs an upper size limit (max, length, size) on an array, map or set, and a2ui sets none (only ComponentsListSchema .min(1)); runtime-js imports no zod itself. Even so it would be bounded by the JS heap limits of the isolated child (Rust is the boundary). Recheck at each a2ui upgrade, and drop this entry once a2ui is on zod >= 4.6.6 (ticket pid-c3pu; triaged 2026-12-07, reviewed 2026-12-27)."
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
fi

# The runtime and codemode children the core's tests run, built with the test hooks.
build_test_children() {
  (cd "$ROOT/core" && cargo build -p pidroid-codemode --bins && cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks)
}

if section no-hooks; then
  cd "$ROOT/core"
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
  # The trusted bundle with the filler debug and dev builds carry.
  cargo nextest run -p pidroid-runtime --features trusted-filler --test trusted
  cargo nextest run -p pidroid-core --features test-hooks --test integration sandbox_process::job_runs_in_child
  build_test_children
  # The lib's unit tests only, which include the one test of the no-hooks build
  # (`agent::tests::origin_rewrite_refused_without_test_hooks`: origin rewrites are refused). Every
  # integration test has the same assertions in the test-hooks pass below, so repeating them here
  # only cost time. This pass still compiles the `not(test-hooks)` code paths.
  cargo nextest run -p pidroid-core --lib
fi

if section workspace; then
  cd "$ROOT/core"
  build_test_children
  # nextest runs each test in its own process, so tests of different binaries overlap; the few that
  # assert tight wall-clock bounds run one at a time (core/.config/nextest.toml).
  # --no-fail-fast: nextest otherwise stops after the first failure (with the retries), hiding later ones, even
  # with NEXTEST_NO_FAIL_FAST=1. A failing command still ends the section.
  # A real-tree test (runtime-js/dist/base, built above) that would skip is a failure in this pass too.
  profile_args=()
  if [ "$QUICK" = 1 ]; then profile_args=(--profile quick); fi
  PIDROID_REQUIRE_REAL_TREE=1 cargo nextest run --no-fail-fast "${profile_args[@]}" "${partition_args[@]}" \
    --workspace --features pidroid-core/test-hooks
  if [ "$QUICK" = 1 ]; then
    echo "== workspace: Rolldown and doctest passes skipped (--quick) =="
  elif first_part; then
    # The JS build crate: its `build` feature (Rolldown) is off in the workspace pass. After the npm build
    # above, so the real tree and the generated files it imports exist; a skipped test is a failure here.
    PIDROID_REQUIRE_REAL_TREE=1 cargo nextest run --no-fail-fast -p pidroid-bundle --features build
    # nextest does not run doctests.
    cargo test --workspace --doc --features pidroid-core/test-hooks
  fi
fi

if section remote; then
  cd "$ROOT/core"
  build_test_children
  # The device and the CLI run the agent's runtime in a `pidroid-runtime` child (RemoteFactory,
  # Phase 4 Task 12); the pass above boots most agent tests in process (tests/common `factory()`).
  # These suites run again with each runtime in a child (the test-hooks `pidroid-runtime` built
  # above), so the shipped path has the same agent-level and adversarial evidence (final review I1).
  # Every runtime-facing adversarial suite joins this pass (Phase 4b preflight G12). Only the pure
  # frame proptests (`adversarial_boundary`'s Parts A and B and its converter and codemode frames,
  # which build their own child over test pipes) do not depend on it. Each suite is a module of the
  # integration binary (pidroid-core/tests/integration.rs).
  remote_suites=(turn agent_lifecycle retry ext_propose adversarial_exfil adversarial_approvals adversarial_mcp
    adversarial_spend adversarial_oauth adversarial_boundary adversarial_egress adversarial_persist adversarial_secrets)
  remote_filter="test(/^($(IFS='|'; echo "${remote_suites[*]}"))::/)"
  PIDROID_TEST_RUNTIME=remote cargo nextest run --no-fail-fast "${partition_args[@]}" -p pidroid-core --features test-hooks \
    --test integration -E "$remote_filter"
fi

if section cleanup; then
  # Every test target and feature set leaves a ~100-300 MB executable in debug/deps, and a changed
  # source leaves the old-hash copy behind. Delete the test executables no pass of this run used: only
  # files named like a test binary of this workspace (never a bin's own copy, rlib, rmeta or .so), only
  # in debug/deps, and only when neither modified nor read for an hour, so a checkout sharing this
  # target dir keeps what it just built or reused (access times can be off on a noatime mount, where
  # only the modification time protects a binary). Any failure here skips the cleanup; it never fails
  # the run.
  # `cargo nextest list` rebuilds any test binary that is missing: start --from an earlier section after deleting binaries.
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
fi

if [ "$SKIP_FLUTTER" = 1 ]; then
  echo "== ui: skipped (--skip-flutter) =="
elif section ui; then
    command -v flutter >/dev/null || need_toolchain "flutter" "--skip-flutter"
    for tool in flutter_rust_bridge_codegen cargo-expand; do
      if ! command -v "$tool" >/dev/null; then
        echo "FAIL: Flutter is installed but $tool is missing: run `mise install`" >&2
        exit 1
      fi
    done
    echo "== ui: format, analyze, test =="
    "$ROOT/scripts/emulator-selftest.sh" --check-shards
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
fi

if [ "$SKIP_ANDROID" = 1 ]; then
  echo "== android: skipped (--skip-android or --skip-flutter) =="
elif section android; then
    if [ -z "${ANDROID_HOME:-}" ] || [ -z "${ANDROID_NDK_HOME:-}" ]; then
      need_toolchain "the Android SDK and NDK (ANDROID_HOME, ANDROID_NDK_HOME; `mise run setup-android` installs them)" "--skip-android"
    fi
    # Builds the Rust core for x86_64 in both feature sets (debug: test-hooks; release: none)
    # through scripts/build-android-libs.sh; arm64 is built by the default-ABI APK builds (Q14).
    echo "== android: unit tests and both APKs (x86_64) =="
    if ! command -v flutter >/dev/null; then
      echo "FAIL: the Android build needs Flutter: run `mise install`" >&2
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
    cd "$ROOT/ui/android"
    ./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 \
      :app:testDebugUnitTest :app:assembleRelease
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

    # The release checks (manifest, libraries, ABI, certificate; Phase 4b Task 1, preflight R1).
    # The release workflow runs the same script on the exact arm64 file it publishes
    # (docs/release/checklist.md).
    "$ROOT/scripts/release-check.sh" --abi x86_64 "$release_apk"
    # Its certificate rules on small signed and unsigned APKs (throwaway keys, removed on exit).
    "$ROOT/scripts/release-check-test.sh" "$release_apk"
    # The release notes' extraction from docs/CHANGELOG.md.
    "$ROOT/scripts/changelog-section-test.sh"
    # What a "Release" run builds and drafts.
    "$ROOT/scripts/release-decide-test.sh"
    # What the "Publish release" workflow publishes.
    "$ROOT/scripts/release-publish-test.sh"
    # What a later commit makes a release run again, and the journeys a failed run reruns.
    "$ROOT/scripts/release-retest-test.sh"
    # Which jobs scripts/pr-checks.sh picks, and the lines a watcher of its run waits for.
    "$ROOT/scripts/pr-checks-test.sh"

    so="$(mktemp)"
    rtl="$(mktemp)"
    trap 'rm -f "$so" "$rtl"' EXIT
    unzip -p "$release_apk" lib/x86_64/libpidroid_core.so >"$so"
    unzip -p "$release_apk" lib/x86_64/libpidroid_runtime.so >"$rtl"
    # No library holds the agent bundle's bytecode, except as the
    # prefilled cache entry inside the base archive (`base-cache/` of the gzip tar embedded in libpidroid_core.so). The
    # entry's and its largest chunk's bytecode (seven 64-byte windows each) are read from that archive; each must be in
    # the archive's decompressed bytes (the positive control: the check finds something) and in no library as raw bytes,
    # the core's and the runtime's included. Never by a chunk's name, which the core keeps to resolve the child's imports.
    echo "== android: the release libraries hold no agent bundle outside the base archive's cache =="
    node "$ROOT/scripts/base-archive.mjs" patterns "$so" "$rtl"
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
fi
echo "== all selected steps passed =="
