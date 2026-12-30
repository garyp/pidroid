#!/usr/bin/env bash
# Tests of scripts/release-retest.sh, and of the journey rerun list and shards.txt check of
# scripts/emulator-selftest.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_CONFIG_GLOBAL="$tmp/gitconfig" GIT_CONFIG_NOSYSTEM=1
git config --global user.name test
git config --global user.email test@example.com
git config --global init.defaultBranch main
git config --global maintenance.auto false

fail() { echo "FAIL: release-retest: $*" >&2; exit 1; }

git init -q "$tmp/repo"
cd "$tmp/repo"
mkdir -p scripts .github ui/android/app
cp "$here/release-retest.sh" "$here/pr-checks.sh" "$here/emulator-selftest.sh" scripts/
cp "$here/../.github/ci-filters.yml" .github/
gradle=ui/android/app/build.gradle.kts
printf '    minSdk = 34\n    versionName = "1.0.0"\n' >"$gradle"
git add -A && git commit -qm base
base="$(git rev-parse HEAD)"

# check <expected summary> <file>...: a commit on the base that writes those files.
check() {
  local want="$1" f got
  shift
  git checkout -q -B change "$base"
  for f in "$@"; do
    mkdir -p "$(dirname "$f")"
    echo change >>"$f"
  done
  git add -A && git commit -qm change
  got="$(scripts/release-retest.sh "$base" change | grep '^rerun:')" || fail "$*: no summary"
  [ "$got" = "rerun: $want" ] || fail "$*: got '$got', want 'rerun: $want'"
}

all="core ui android emulator"
check nothing .tickets/pid-1.md docs/design.md .agents/skills/x/SKILL.md CLAUDE.md README.md
check documents docs/CHANGELOG.md docs/release/known-limits.md
check core core/pidroid-core/tests/git_tool.rs core/pidroid-core/tests/common/mod.rs
check core runtime-js/test/git.test.mjs
# The emulator's mock GitHub imports these.
check "$all" runtime-js/test/fixtures/git-server.mjs
check ui ui/test/about_page_test.dart
check "ui android emulator" ui/lib/main.dart
check "ui android emulator" ui/android/app/src/main/A.kt
check "$all" core/pidroid-core/src/lib.rs
# Shipped in the app: agent docs, and the fixtures the debug APK's mock and self-tests are built from.
check "$all" runtime-js/agent-docs/docs/extensions.md
check "$all" core/pidroid-core/tests/fixtures/anthropic_hello.sse
check "$all" core/pidroid-core/src/tests/x.rs
check "$all" scripts/build-android-libs.sh
check "$all" mise.toml
check "$all" LICENSE
check "$all" something-new
check "$all" .tickets/pid-1.md core/pidroid-core/src/lib.rs
check "core ui" core/pidroid-core/tests/a.rs ui/test/b.dart

# versionName alone is a document change; any other line of the Gradle file is not.
gradle_check() { # $1 expected, $2 sed expression
  local got
  git checkout -q -B change "$base"
  sed -i "$2" "$gradle"
  git commit -qam change
  got="$(scripts/release-retest.sh "$base" change | grep '^rerun:')"
  [ "$got" = "rerun: $1" ] || fail "gradle $2: got '$got', want 'rerun: $1'"
}
gradle_check documents 's/1\.0\.0/1.1.0/'
gradle_check "ui android emulator" 's/34/35/'

# A removed file counts.
git checkout -q -B change "$base"
git rm -q "$gradle"
git commit -qm removed
[ "$(scripts/release-retest.sh "$base" change | grep '^rerun:')" = "rerun: ui android emulator" ] || fail "a removal was missed"

if scripts/release-retest.sh no-such-commit >/dev/null 2>&1; then fail "an unknown commit passed"; fi

# The journeys to run again after a failed run: those without a PASS line, their chains whole.
mkdir -p ui/integration_test
printf "  pidroidTest('%s', (tester) async {\n" one two three four five >ui/integration_test/app_test.dart
printf '# chains\n10 one,two\n5 three\n5 four\n5 five\n' >ui/integration_test/shards.txt
rerun() { # $1 expected, $2 requested tests, the rest the log's lines
  local want="$1" tests="$2" got
  shift 2
  printf '%s\n' "$@" >"$tmp/log"
  got="$(scripts/emulator-selftest.sh --rerun-list "$tmp/log" "$tests")"
  [ "$got" = "$want" ] || fail "rerun list of $tests after '$*': got '$got', want '$want'"
}
rerun four one,two,three,four 'PASS one (1 ms)' 'PASS two (1 ms)' 'PASS three (1 ms)' 'FAIL four: boom'
# A chain runs whole, and a journey the run never reached runs.
rerun one,two,five one,two,three,five 'PASS one (1 ms)' 'FAIL two: boom' 'PASS three (1 ms)'
# Every journey passed but the run failed (a drive, say): all of them.
rerun three,four three,four 'PASS three (1 ms)' 'PASS four (1 ms)'
# A journey whose drive failed runs again though it passed: its result is the first after the DRIVE line. Drive
# numbers start over in each shard's log.
rerun four,five three,four,five 'DRIVE 1 back' 'PASS three (1 ms)' 'DRIVE 1 back' 'PASS four (1 ms)' \
  'DRIVE-FAIL 1: no node' 'FAIL five: boom'

# The check of shards.txt that the PR checks run.
printf "  pidroidTest('%s', (tester) async {\n" one two export_restore >ui/integration_test/app_test.dart
shards() { # $1 the message it fails with, empty to pass; the rest shards.txt's lines
  local want="$1" out status=0
  shift
  printf '%s\n' "$@" >ui/integration_test/shards.txt
  out="$(scripts/emulator-selftest.sh --check-shards 2>&1)" || status=$?
  if [ -z "$want" ]; then
    [ "$status" = 0 ] || fail "shards '$*' failed: $out"
  else
    [ "$status" != 0 ] || fail "shards '$*' passed"
    grep -qF -- "$want" <<<"$out" || fail "shards '$*': no '$want' in: $out"
  fi
}
shards '' '# a comment' '' '10 one,two # a chain' '5 export_restore'
shards 'not "<seconds> <test>[,<test>...]": 10 one two' '10 one two' '5 export_restore'
shards 'unknown test three' '10 one,two,three' '5 export_restore'
shards 'tests not listed: two' '10 one' '5 export_restore'
shards 'one is listed twice' '10 one,two' '5 one' '5 export_restore'

echo "release-retest: all checks passed"
