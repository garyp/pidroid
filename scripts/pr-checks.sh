#!/usr/bin/env bash
# The PR checks of .github/workflows/ci.yml, run by CI step by step and locally as one command.
# Which jobs a change needs comes from .github/ci-filters.yml, which CI reads too.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FILTERS="$ROOT/.github/ci-filters.yml"
# The local jobs, and the steps of them that ci.yml and the rust-tests action call one by one.
JOBS="pr-checks-test rustfmt rust rust-affected runtime-js flutter kotlin"
STEPS="rust-runtime-js rust-runtime-js-checks rust-build rust-build-tests rust-quick-tier rust-no-hooks flutter-catalogs flutter-checks kotlin-setup kotlin-tests"

usage() {
  printf '%s\n' \
    "usage: scripts/pr-checks.sh                 run the PR checks the branch's changes need (against origin/main)" \
    "       scripts/pr-checks.sh --apk           run them and build the emulator journeys' debug APK beside them" \
    "       scripts/pr-checks.sh --list          print those jobs without running them" \
    "       scripts/pr-checks.sh --rebased COMMIT  after a rebase of COMMIT, which the checks passed on, run only" \
    "                                            the jobs that what came in can affect (--list --rebased: print them)." \
    "                                            COMMIT must be one a passing run on a clean tree recorded" \
    "       scripts/pr-checks.sh --filters PATH... print each path, a tab, and the ci-filters.yml filters it matches" \
    "       scripts/pr-checks.sh NAME...         run these jobs or CI steps: $JOBS; $STEPS" \
    "       scripts/pr-checks.sh --self-check    check that ci.yml runs nothing this script lacks" \
    "A run of checks prints a timestamped line at the start of each job and step, and its time at the end of each" \
    "that passes. Its last line is PR_CHECKS_EXIT=<status>, on success and failure."
}

# The patterns of filter $1, aliases expanded.
patterns() {
  awk -v want="$1" '
    function add(g, v) { list[g, ++count[g]] = v }
    /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
    /^[^[:space:]]/ {
      name = $1; sub(/:$/, "", name)
      if ($2 ~ /^&/) of[substr($2, 2)] = name
      next
    }
    /^  - / {
      p = $2
      if (p ~ /^\*[a-z]/) { src = of[substr(p, 2)]; for (i = 1; i <= count[src]; i++) add(name, list[src, i]) }
      else add(name, p)
    }
    END { for (i = 1; i <= count[want]; i++) print list[want, i] }
  ' "$FILTERS"
}

# Whether path $1 matches filter $2. `**` crosses directories; `*` stays in one.
matches() {
  local path="$1" p re any=$'\001'
  while IFS= read -r p; do
    re="${p//./\\.}"
    re="${re//\*\*/$any}"
    re="${re//\*/[^/]*}"
    re="${re//$any/.*}"
    [[ "$path" =~ ^${re}$ ]] && return 0
  done < <(patterns "$2")
  return 1
}

# The files that differ from where the branch left origin/main, committed or not.
changed_files() {
  local base
  if ! base="$(git -C "$ROOT" merge-base origin/main HEAD)"; then
    echo "FAIL: no merge base with origin/main: run \`git fetch origin main\` (a shallow clone may need --deepen)" >&2
    return 1
  fi
  git -C "$ROOT" diff --name-only --no-renames "$base"
  git -C "$ROOT" ls-files --others --exclude-standard
}

# Sets core, js, ui and android to 1 for the filters that the changed files ($1) match.
apply_filters() {
  local f group
  core="" js="" ui="" android=""
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    for group in core js ui android; do
      if [ -z "${!group}" ] && matches "$f" "$group"; then printf -v "$group" 1; fi
    done
  done <<<"$1"
}

# Tests of repositories at the size limits: they take minutes and can exceed a CPU budget on a shared
# machine (pid-pvfa). The release's full suite runs them.
SCALE_TESTS="clones_100_000_files clones_three_million_objects status_of_100_000_files switch_and_pull_100_000_files merge_and_abort_100_000_files
  a_few_files_in_a_huge_repository stop_ends_a_clone_in_each_phase
  isomorphic_gits_commands_on_the_most_files_they_take isomorphic_gits_commands_on_the_widest_folder_they_take"

# The pidroid-core integration test modules for the changed files $1, one per line. The quick tier
# runs few of them, so a changed built-in or core extension (runtime-js/src/{builtins,core}/<dir>)
# picks its own: those named after <dir>, and those that call one of its tools, from a script
# (`tools.<name>`) or as the model (`tool_call_sse("<name>"` or `("<name>", json!`). A test that
# reaches a tool any other way is not found. A new runtime-js source file, a build-config.json change or
# an added `defineExtension` can register an extension, so each picks the reserved-name test. A changed
# pidroid-core source file picks the modules named after it (card.rs picks source_card), so a test
# named for something else is not found. A change to the trusted side or its interface (core/trusted*) picks the
# modules that cross the seam. The job leaves out SCALE_TESTS.
affected_tests() {
  local f dir src stem names tests="$ROOT/core/pidroid-core/tests" registry="" out=()
  if git -C "$ROOT" diff -U0 "$(git -C "$ROOT" merge-base origin/main HEAD)" -- 'runtime-js/src/*.ts' ':!*.test.ts' |
    grep -E '^\+.*defineExtension\(' >/dev/null; then registry=1; fi
  while IFS= read -r f; do
    case "$f" in
      *.test.ts) continue ;;
      runtime-js/build-config.json) registry=1 ;;
      runtime-js/src/*) git -C "$ROOT" cat-file -e "origin/main:$f" 2>/dev/null || registry=1 ;;
    esac
    [[ "$f" =~ ^(runtime-js/src/(builtins|core)/([^/]+))/ ]] || continue
    src="$ROOT/${BASH_REMATCH[1]}"
    dir="${BASH_REMATCH[3]}"
    stem="${dir//-/_}"
    for f in "$tests/$stem".rs "$tests/$stem"_*.rs; do
      if [ -e "$f" ]; then out+=("$(basename "$f" .rs)"); fi
    done
    [ -d "$src" ] || continue
    names="$(grep -rhoE --include='*.ts' --exclude='*.test.ts' '^[[:space:]]+name: "[a-z][a-z0-9_]*"' "$src" |
      cut -d'"' -f2 | sort -u | paste -sd'|' - || true)" # a directory may define no tool
    [ -n "$names" ] || continue
    # -z: a model's call may span lines.
    for f in $(grep -lzP "tools\\.($names)(?![a-z0-9_])|tool_calls?_sse\\w*\\(\\s*(&\\[\\s*)?\\(?\\s*\"($names)\"|\\(\\s*\"($names)\",\\s*&?(serde_json::)?json!" "$tests"/*.rs); do
      out+=("$(basename "$f" .rs)")
    done
  done <<<"$1"
  # pidroid-core's own source: the modules named after the changed file.
  while IFS= read -r f; do
    [[ "$f" =~ ^core/pidroid-core/src/(.+)\.rs$ ]] || continue
    stem="${BASH_REMATCH[1]}"
    case "$stem" in
      # A whole directory's modules take too long, so these pick only the directory's namesake.
      */mod | */types) stem="${stem%/*}" stem="${stem##*/}" names="$tests/$stem.rs" ;;
      *) stem="${stem##*/}" names="" ;;
    esac
    if [ "$stem" = proposal ]; then stem=propose; fi # ext_propose and skills_propose test proposals
    if [ -z "$names" ]; then names="$tests/$stem.rs $tests/${stem}_*.rs $tests/*_$stem.rs"; fi
    for f in $names; do # unquoted: expands the globs
      if [ -e "$f" ]; then out+=("$(basename "$f" .rs)"); fi
    done
  done <<<"$1"
  if grep -q '^core/trusted' <<<"$1"; then out+=(exchanges approvals broker gateway ui_inbox); fi
  if [ -n "$registry" ]; then out+=("tool_views::registry_names_are_reserved_against_the_booted_registry"); fi
  if [ ${#out[@]} -gt 0 ]; then printf '%s\n' "${out[@]}" | sort -u; fi
}

# Whether the changed files $1 include a runtime-js source file other than a test. pidroid-core's `jsbuild`
# unit tests build, edit and read that source.
js_source_changed() {
  grep -E '^runtime-js/src/' <<<"$1" | grep -v '\.test\.ts$' >/dev/null
}

# The jobs ci.yml's `if:` conditions pick (`--self-check` pins those conditions), and rust-affected and
# pr-checks-test, which only a local run has.
select_jobs() {
  local out=()
  if grep -qxE 'scripts/pr-checks(-test)?\.sh' <<<"${files-}"; then out+=(pr-checks-test); fi
  if [ -n "$core" ]; then out+=(rustfmt rust); fi
  # With a core change, `rust` already runs the `jsbuild` unit tests.
  if [ -n "$(affected_tests "${files-}")" ] || { [ -z "$core" ] && js_source_changed "${files-}"; }; then
    out+=(rust-affected)
  fi
  if [ -n "$js" ] && [ -z "$core" ]; then out+=(runtime-js); fi
  if [ -n "$ui" ] || [ -n "$js" ]; then out+=(flutter); fi
  if [ -n "$android" ]; then out+=(kotlin); fi
  echo "${out[*]:-}"
}

# The commits a run of all the branch's jobs passed on, one id per line, shared by every worktree.
passed_record() {
  echo "$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)/pidroid-pr-checks-passed"
}

# The commit a run is about to check, or nothing when what it checks is not exactly a commit.
clean_head() {
  if [ -z "$(git -C "$ROOT" status --porcelain)" ]; then git -C "$ROOT" rev-parse HEAD; fi
}

# What a change to file $1, come in from main, can alter: the jobs, `js-checks` for the runtime-js
# typecheck and tests (the runtime-js job, or part of rust), or `all`.
reached_by() {
  local f="$1" out="" placed=""
  case "$f" in
    # The toolchain pins: every job builds or tests with them, though only some filters watch them.
    mise.toml | mise.lock) echo all; return ;;
  esac
  if matches "$f" shared; then echo all; return; fi
  if matches "$f" core; then placed=1 out+=" rustfmt rust rust-affected js-checks"; fi
  # The Rust tests embed the built runtime-js, and the Dart tests read it.
  if matches "$f" js; then placed=1 out+=" rust rust-affected js-checks flutter"; fi
  if matches "$f" ui; then placed=1 out+=" flutter"; fi
  if matches "$f" android; then placed=1 out+=" kotlin"; fi
  # Files a job's tests read that its filter does not have.
  case "$f" in
    core/schema/tests/a2ui/*) out+=" flutter" ;;
  esac
  case "$f" in
    ui/test/fixtures/surfaces/* | ui/android/app/build.gradle.kts) out+=" rust rust-affected" ;;
  esac
  # The Robolectric run compiles the Dart app.
  case "$f" in
    ui/lib/*) out+=" kotlin" ;;
  esac
  case "$f" in
    ui/lib/* | ui/test/fixtures/* | ui/pubspec.lock | .agents/skills/tickets/SKILL.md) out+=" js-checks" ;;
  esac
  # Of the files no filter has, only tickets, documents and agent files reach no check.
  if [ -z "$placed" ] && ! [[ "$f" == .tickets/* || "$f" == .agents/* || "$f" == .claude/* || "$f" == docs/* ||
    ("$f" != */* && "$f" == *.md) ]]; then
    echo all
    return
  fi
  echo "$out"
}

# For --rebased: sets `rerun` and `kept` from the branch's jobs ($jobs). The results of $REBASED are kept
# only when a run passed on it and HEAD is exactly the merge of it into the new base, so every difference from
# what was tested came from main; anything else runs all the jobs. What came in is judged both where main
# changed it and where it landed on the branch, which differ for a file the branch moved.
plan_rebased() {
  local tested new_base old_base merged status=0 f reached=" " job why="" selected
  rerun="$jobs" kept=""
  if ! tested="$(git -C "$ROOT" rev-parse --verify -q "$REBASED^{commit}")"; then
    why="no commit $REBASED"
  elif ! grep -qxF "$tested" "$(passed_record)" 2>/dev/null; then
    why="no passing run recorded for $REBASED"
  elif [ -n "$(git -C "$ROOT" status --porcelain)" ]; then
    why="uncommitted changes"
  else
    new_base="$(git -C "$ROOT" merge-base origin/main HEAD)"
    merged="$(git -C "$ROOT" merge-tree --write-tree "$new_base" "$tested")" || status=$?
    if [ "$status" = 1 ]; then
      why="conflicts between $REBASED and the new base"
    elif [ "$status" != 0 ] || ! old_base="$(git -C "$ROOT" merge-base "$tested" "$new_base")"; then
      why="git cannot merge $REBASED with the new base"
    elif [ "$(head -n 1 <<<"$merged")" != "$(git -C "$ROOT" rev-parse 'HEAD^{tree}')" ]; then
      why="HEAD is not a clean rebase of $REBASED"
    else
      while IFS= read -r f; do
        [ -n "$f" ] || continue
        selected="$(reached_by "$f")"
        if [ "$selected" = all ]; then why="incoming $f"; break; fi
        reached+="$selected "
      done < <(
        git -C "$ROOT" diff --name-only --no-renames "$old_base" "$new_base"
        git -C "$ROOT" diff --name-only --no-renames "$tested" HEAD
      )
    fi
  fi
  if [ -n "$why" ]; then
    echo "full run: $why"
    return 0
  fi
  rerun=""
  for job in $JOBS; do
    selected=""
    if [[ " $jobs " == *" $job "* ]]; then
      case "$job" in
        runtime-js) [[ "$reached" != *" js-checks "* ]] || selected=1 ;;
        *) [[ "$reached" != *" $job "* ]] || selected=1 ;;
      esac
      [ -n "$selected" ] || kept+=" $job"
    elif [ "$job" = runtime-js ] && [ -n "$js" ] && [[ "$reached" == *" js-checks "* && "$rerun " != *" rust "* ]]; then
      # The branch's JS checks ran as part of rust, which keeps its result: they run on their own.
      selected=1
    fi
    [ -z "$selected" ] || rerun+=" $job"
  done
  rerun="${rerun# }" kept="${kept# }"
}

# Fails unless what was found ($2) is what this script mirrors ($3).
expect() {
  if [ "$2" != "$3" ]; then
    printf 'FAIL: %s differ from what scripts/pr-checks.sh mirrors.\nexpected:\n%s\nfound:\n%s\n' "$1" "$3" "$2" >&2
    return 1
  fi
}

# Fails when ci.yml or the rust-tests action holds a job, condition or command that this script
# does not mirror. A deliberate change to one of them changes the matching list here too.
self_check() {
  local ci="$ROOT/.github/workflows/ci.yml" action="$ROOT/.github/actions/rust-tests/action.yml" bad=0 line step
  expect "ci.yml's jobs" \
    "$(awk '/^jobs:/ { on = 1; next } on && /^  [a-z0-9_-]+:$/ { sub(/:$/, "", $1); print $1 }' "$ci")" \
    "$(printf '%s\n' changes rust-format rust-tests runtime-js flutter kotlin)" || bad=1
  # One line per `if:`, in file order.
  expect "ci.yml's if: conditions" "$(sed -n 's/^ *if: //p' "$ci")" "$(printf '%s\n' \
    "needs.changes.outputs.core == 'true' || github.event_name == 'workflow_dispatch'" \
    "needs.changes.outputs.core == 'true' || github.event_name == 'workflow_dispatch'" \
    "needs.changes.outputs.js == 'true' || github.event_name == 'workflow_dispatch'" \
    "needs.changes.outputs.js == 'true' && needs.changes.outputs.core != 'true'" \
    "needs.changes.outputs.ui == 'true' || needs.changes.outputs.js == 'true' || github.event_name == 'workflow_dispatch'" \
    "needs.changes.outputs.android == 'true' || github.event_name == 'workflow_dispatch'")" || bad=1
  expect "the filters in ci-filters.yml" "$(sed -n 's/^\([a-z_-]*\):.*/\1/p' "$FILTERS")" \
    "$(printf '%s\n' shared core js ui android)" || bad=1
  # The filter reader takes plain paths with `*` and `**`, and aliases; CI would accept more.
  if grep -E '^  - ' "$FILTERS" | grep -qvE '^  - (\*[a-z_-]+|[A-Za-z0-9_./*-]*[A-Za-z0-9_./-][A-Za-z0-9_./*-]*)$'; then
    echo "FAIL: ci-filters.yml has a pattern scripts/pr-checks.sh cannot read" >&2
    bad=1
  fi
  # A local run of the jobs reaches every step.
  for step in $STEPS; do
    if ! grep -qE "^ +(if .*then )?run $step(;|$)" "${BASH_SOURCE[0]}"; then
      echo "FAIL: no local job runs the step $step" >&2
      bad=1
    fi
  done
  # Every command of ci.yml is this script, apart from installing the Rust toolchain.
  while IFS= read -r line; do
    case "$line" in
      "rustup toolchain install" | "scripts/pr-checks.sh --self-check") ;;
      "scripts/pr-checks.sh "*)
        step="${line#scripts/pr-checks.sh }"
        if [[ " $JOBS $STEPS " != *" $step "* ]]; then echo "FAIL: ci.yml runs the unknown step $step" >&2; bad=1; fi
        ;;
      *) echo "FAIL: ci.yml runs '$line' directly: make it a step of scripts/pr-checks.sh" >&2; bad=1 ;;
    esac
  done < <(sed -n 's/^ *\(- \)\{0,1\}run: //p' "$ci")
  # The action frees disk space, sets the build settings and installs Rust itself; the rest is here.
  expect "the rust-tests action's run steps" \
    "$(awk '/^    - run:/ { print "(unnamed)" } /^    - (name|uses):/ { name = $0; sub(/^    - (name|uses): /, "", name) } /^      run:/ { print name }' "$action")" \
    "$(printf '%s\n' "Free disk space" "Build settings" "Rust" "Build runtime-js")" || bad=1
  if ! grep -q '^      run: scripts/pr-checks.sh rust-runtime-js$' "$action"; then
    echo "FAIL: the rust-tests action does not build runtime-js through scripts/pr-checks.sh" >&2
    bad=1
  fi
  return "$bad"
}

# The build settings of scripts/test.sh, so each step reuses what the ones before it built.
rust_env() {
  export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
  export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
  export CARGO_PROFILE_DEV_STRIP="${CARGO_PROFILE_DEV_STRIP:-symbols}"
  export PIDROID_MIN_FREE_GB="${PIDROID_MIN_FREE_GB:-0}"
}

# --apk: the debug APK for an emulator run (x86_64), built in the background once the Rust job has
# built runtime-js, so that both read one tree and neither rewrites it under the other: the APK build
# skips the npm build, and the Flutter job skips its `npm ci`. Started any earlier, `npm ci` removes
# node_modules under the APK build. Without a Rust job it starts after the checks.
APK="" APK_PID="" APK_LOG="" APK_RC=""
start_apk() {
  APK_LOG="$(mktemp "${TMPDIR:-/tmp}/pidroid-apk.XXXXXX")"
  echo "===== debug APK: building in the background, log in $APK_LOG ====="
  (
    # The lock of scripts/emulator-selftest.sh's APK build; fd 9 is closed for what runs under it,
    # so that no Gradle daemon keeps it.
    mkdir -p "$ROOT/ui/android/app/build"
    exec 9>"$ROOT/ui/android/app/build/emulator-selftest.lock"
    flock 9
    cd "$ROOT/ui"
    flutter pub get 9>&-
    cd android
    ./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 :app:assembleDebug 9>&-
  ) >"$APK_LOG" 2>&1 &
  APK_PID=$!
}

# Waits for the APK build, if one is running, and keeps its exit status in APK_RC.
wait_apk() {
  [ -n "$APK_PID" ] && [ -z "$APK_RC" ] || return 0
  echo "===== debug APK: waiting for the build ====="
  if wait "$APK_PID"; then APK_RC=0; else APK_RC=$?; fi
}

# Runs on every exit, a failed check included, so that no build is left running into the next run.
report_apk() {
  [ -n "$APK_PID" ] || return 0
  wait_apk
  if [ "$APK_RC" != 0 ]; then
    tail -n 40 "$APK_LOG" >&2
    echo "FAIL: the debug APK build failed: $APK_LOG" >&2
    return 1
  fi
  echo "===== debug APK built: ui/android/app/build/outputs/apk/debug/app-debug.apk ====="
}

# Runs one job or step. Each body is a subshell, so its directory and variables stay in it; `set -e`
# holds inside as long as no caller tests the result.
run() {
  local started=$SECONDS
  echo "===== $1: $(git -C "$ROOT" rev-parse --short HEAD) $(date +%H:%M:%S) ====="
  case "$1" in
    pr-checks-test) ("$ROOT/scripts/pr-checks-test.sh") ;;
    rustfmt) (rust_env; "$ROOT/scripts/test.sh" --only format --skip-flutter) ;;
    rust-runtime-js) (
      # The runtime-js tree the Rust tests read. Debug host tools share their dependencies with the
      # test build, and the prefilled bytecode cache comes out the same.
      rust_env
      cd "$ROOT/runtime-js"
      dist="$ROOT/runtime-js/dist"
      npm ci
      (cd ../core && cargo build --keep-going -p pidroid-bundle --features build)
      export PIDROID_BUNDLE_BIN="$ROOT/core/target/debug/pidroid-bundle"
      npm run build
      npm run build:conformance
      npm run intl-audit
      (cd ../core && cargo run -p pidroid-core --bin pidroid-prefill \
        --features convert-child,in-process-runtime -- "$dist/base" "$dist")
    ) ;;
    rust-runtime-js-checks) (
      # Before rust-build, which builds pidroid-bundle without its bundler.
      cd "$ROOT/runtime-js"
      export PIDROID_BUNDLE_BIN="$ROOT/core/target/debug/pidroid-bundle"
      npm run typecheck
      npm test
    ) ;;
    rust-build) (rust_env; cd "$ROOT/core"; cargo build --keep-going --workspace --features pidroid-core/test-hooks) ;;
    # Every test binary, including those the quick tier does not run, so none fails to compile.
    rust-build-tests) (rust_env; cd "$ROOT/core"; cargo nextest run --no-run --workspace --features pidroid-core/test-hooks) ;;
    rust-quick-tier) (rust_env; "$ROOT/scripts/test.sh" --only workspace --skip-flutter --quick) ;;
    # The lib's unit tests without test hooks, which the release's `no-hooks` section runs: a test that
    # relies on a hook fails only there. CI's Rust job does not run this.
    rust-no-hooks) (
      rust_env
      cd "$ROOT/core"
      cargo build -p pidroid-codemode --bins
      cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks
      cargo nextest run --no-fail-fast -p pidroid-core --lib
    ) ;;
    rust)
      run rust-runtime-js
      # CI runs these in the Rust job when runtime-js is affected too; a job named by hand runs them.
      if [ -n "${js-1}" ]; then run rust-runtime-js-checks; fi
      if [ -n "$APK" ]; then PIDROID_JS_BUILT=1 start_apk; fi
      run rust-build
      run rust-build-tests
      run rust-quick-tier
      run rust-no-hooks
      ;;
    rust-affected) (
      files="$(changed_files)"
      tests="$(affected_tests "$files")"
      lib=""
      if [ -z "${core-}" ] && js_source_changed "$files"; then lib=1; fi
      if [ -z "$tests$lib" ]; then echo "no affected tests"; exit 0; fi
      echo "${lib:+jsbuild:: (lib unit tests)}"
      echo "$tests"
      # `rust` builds the runtime-js tree; without a core change nothing has yet.
      if [ -z "${core-}" ]; then run rust-runtime-js; fi
      filter=""
      for t in $tests; do
        # A module, or one test of one.
        if [[ "$t" == *::* ]]; then term="test(=$t)"; else term="test(/^$t::/)"; fi
        filter="${filter:+$filter | }$term"
      done
      for t in $SCALE_TESTS; do filter="($filter) - test(=git_tool::$t)"; done
      rust_env
      cd "$ROOT/core"
      cargo build -p pidroid-codemode --bins
      cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks
      if [ -n "$lib" ]; then
        cargo nextest run --no-fail-fast -p pidroid-core --features test-hooks --lib -E 'test(/^jsbuild::/)'
      fi
      if [ -n "$tests" ]; then
        cargo nextest run --no-fail-fast -p pidroid-core --features test-hooks --test integration -E "$filter"
      fi
    ) ;;
    runtime-js) (
      # For a runtime-js change that leaves core alone (else `rust` covers it).
      rust_env
      cd "$ROOT/runtime-js"
      npm ci
      (cd ../core && cargo build -p pidroid-bundle --features build)
      npm run build
      npm run build:conformance
      npm run typecheck
      npm test
      npm run intl-audit
    ) ;;
    flutter-catalogs) (cd "$ROOT/runtime-js"; [ -n "$APK_PID" ] || npm ci; npm run catalogs) ;;
    flutter-checks) (
      # Otherwise only a `ui` emulator run reads shards.txt.
      "$ROOT/scripts/emulator-selftest.sh" --check-shards
      cd "$ROOT/ui"
      flutter pub get
      "$ROOT/scripts/format.sh" --check dart
      flutter analyze
      flutter test
    ) ;;
    flutter)
      run flutter-catalogs
      run flutter-checks
      ;;
    kotlin-setup) (
      # No NDK: these tests build no native code. The mise tasks would otherwise install every tool
      # in mise.toml first.
      cd "$ROOT"
      export MISE_TASK_RUN_AUTO_INSTALL=false PIDROID_ANDROID_NDK=0
      mise run setup-android
      mise run setup-flutter
      cd ui
      flutter pub get
    ) ;;
    kotlin-tests) (
      # Both kinds of unit test (ui/android/TESTING.md). Neither needs the Rust libraries or the JS
      # bundles; the dry run fails if a change makes either pull in the Rust build.
      cd "$ROOT/ui/android"
      for kind in "" "-Ppidroid.robolectric"; do
        # shellcheck disable=SC2086
        tasks="$(./gradlew -q -m -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 $kind :app:testDebugUnitTest)"
        if grep -n 'buildRust' <<<"$tasks"; then
          echo "::error:::app:testDebugUnitTest ${kind:-(plain)} depends on the Rust build"
          exit 1
        fi
        # shellcheck disable=SC2086
        ./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 $kind :app:testDebugUnitTest
      done
    ) ;;
    kotlin)
      wait_apk # one Gradle build of ui/android at a time
      run kotlin-setup
      run kotlin-tests
      ;;
    *)
      echo "FAIL: no commands for job or step $1" >&2
      exit 1
      ;;
  esac
  # Reached only on success: `set -e` ends the run at a failed step.
  echo "===== $1: done in $((SECONDS - started))s ====="
}

# The last line of a run, on success and failure: what a watcher of a background run waits for.
finish() {
  local status=$?
  report_apk || status=1
  echo "PR_CHECKS_EXIT=$status"
  exit "$status"
}

LIST=0 REBASED=""
if [ "${1:-}" = --apk ]; then
  APK=1
  shift
  # The build beside the checks is safe only in the order of the jobs a run picks itself.
  if [ $# -gt 0 ]; then usage >&2; exit 2; fi
fi
case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  --self-check)
    self_check
    echo "ci.yml matches scripts/pr-checks.sh"
    exit 0
    ;;
  --filters)
    shift
    for f in "$@"; do
      apply_filters "$f"
      groups=()
      for group in core js ui android; do [ -z "${!group}" ] || groups+=("$group"); done
      printf '%s\t%s\n' "$f" "${groups[*]:-}"
    done
    exit 0
    ;;
  --list)
    LIST=1
    if [ $# -gt 1 ] && { [ "$2" != --rebased ] || [ $# != 3 ]; }; then usage >&2; exit 2; fi
    ;;
  --rebased)
    if [ $# != 2 ] || [ -n "$APK" ]; then usage >&2; exit 2; fi
    ;;
  -*) usage >&2; exit 2 ;;
  *)
    for name in "$@"; do
      if [[ " $JOBS $STEPS " != *" $name "* ]]; then echo "FAIL: unknown job or step $name" >&2; usage >&2; exit 2; fi
    done
    ;;
esac

# Locally the tools come from mise when it is installed; CI's jobs set up their own.
if [ -z "${GITHUB_ACTIONS:-}" ] && [ -z "${PIDROID_PR_CHECKS_IN_MISE:-}" ] && [ "$LIST" = 0 ]; then
  export PATH="$PATH:$HOME/.local/bin"
  if command -v mise >/dev/null; then
    export MISE_AUTO_INSTALL=0 MISE_EXEC_AUTO_INSTALL=0 CI=true PIDROID_PR_CHECKS_IN_MISE=1
    cd "$ROOT"
    # The run inside mise prints the exit line; a mise that cannot start one has it printed here.
    if [ "$LIST" = 0 ] && ! mise exec -- true; then
      echo "PR_CHECKS_EXIT=1"
      exit 1
    fi
    exec mise exec -- "$ROOT/scripts/pr-checks.sh" ${APK:+--apk} "$@"
  fi
fi

if [ "${1:-}" = --list ]; then shift; fi
if [ "${1:-}" = --rebased ]; then
  REBASED="$2"
  set --
fi

# A signal ends the run with its own status; without these, the EXIT trap could report success.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

if [ $# -gt 0 ] && [ "$LIST" = 0 ]; then
  trap finish EXIT
  for name in "$@"; do run "$name"; done
  exit 0
fi

if [ "$LIST" = 0 ]; then trap finish EXIT; fi
files="$(changed_files)"
apply_filters "$files"
jobs="$(select_jobs)"
echo "PR checks for $(git -C "$ROOT" rev-parse --short HEAD): ${jobs:-none}"
# Device journeys run only at release, so a change to what they look for is checked by hand.
if grep -qE '^(ui/lib|runtime-js/src)/' <<<"$files"; then
  echo "NOTE: if this changes text, layout or approval cards, run the matching device journeys:"
  echo "      docs/agent-memory/journey-subsets.md"
  [ -n "$APK" ] || echo "      scripts/pr-checks.sh --apk builds their debug APK beside the checks."
fi
if [ -n "$REBASED" ]; then
  plan_rebased
  echo "rerun: ${rerun:-none}"
  echo "kept: ${kept:-none}"
  jobs="$rerun"
fi
[ "$LIST" = 1 ] && exit 0
if ! git -C "$ROOT" diff --quiet HEAD; then echo "NOTE: uncommitted changes are included"; fi
self_check
checked="$(clean_head)"
for name in $jobs; do run "$name"; done
if [ -n "$checked" ] && [ "$(clean_head)" = "$checked" ]; then echo "$checked" >>"$(passed_record)"; fi
echo "===== PR checks passed: ${jobs:-none needed} ($(git -C "$ROOT" rev-parse --short HEAD)) ====="
if [ -n "$APK" ] && [ -z "$APK_PID" ]; then start_apk; fi
