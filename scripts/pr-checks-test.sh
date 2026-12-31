#!/usr/bin/env bash
# Tests of scripts/pr-checks.sh: which jobs a change picks, and what a run prints for whoever waits on it.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_CONFIG_GLOBAL="$tmp/gitconfig" GIT_CONFIG_NOSYSTEM=1
git config --global user.name test
git config --global user.email test@example.com
git config --global init.defaultBranch main
git config --global maintenance.auto false
# The tools are stubbed here, so no run goes through mise.
export PIDROID_PR_CHECKS_IN_MISE=1

fail() { echo "FAIL: pr-checks: $*" >&2; exit 1; }

git init -q "$tmp/repo"
cd "$tmp/repo"
mkdir -p scripts .github runtime-js/src/builtins/x
cp "$here/pr-checks.sh" scripts/
cp "$here/../.github/ci-filters.yml" .github/
echo base >runtime-js/src/builtins/x/index.ts
echo base >runtime-js/src/builtins/x/index.test.ts
git add -A && git commit -qm base
git update-ref refs/remotes/origin/main HEAD
base="$(git rev-parse HEAD)"

# listed <expected jobs> <file>...: --list for a commit on the base that writes those files.
listed() {
  local want="$1" f got
  shift
  git checkout -q -B change "$base"
  for f in "$@"; do
    mkdir -p "$(dirname "$f")"
    echo change >>"$f"
  done
  git add -A && git commit -qm change
  got="$(scripts/pr-checks.sh --list | sed -n 's/^PR checks for [0-9a-f]*: //p')"
  [ "$got" = "$want" ] || fail "--list of $*: got '$got', want '$want'"
  if scripts/pr-checks.sh --list | grep -q PR_CHECKS_EXIT; then fail "--list printed PR_CHECKS_EXIT"; fi
}
listed "rust-affected runtime-js flutter" runtime-js/src/builtins/x/index.ts
listed "runtime-js flutter" runtime-js/src/builtins/x/index.test.ts
# This script's own tests are a job of the local checks.
listed "pr-checks-test" scripts/pr-checks-test.sh
listed "pr-checks-test rustfmt rust flutter kotlin" scripts/pr-checks.sh

# A run's output, with the stub for scripts/test.sh (which the rustfmt job calls) exiting with $1.
ran() { # $1 the stub's status, the rest pr-checks.sh's arguments
  printf '#!/bin/sh\nexit %s\n' "$1" >scripts/test.sh
  chmod +x scripts/test.sh
  shift
  status=0
  out="$(scripts/pr-checks.sh "$@" 2>&1)" || status=$?
}
last() { tail -n 1 <<<"$out"; }

ran 0 rustfmt
[ "$status" = 0 ] || fail "a passing step exited $status: $out"
[ "$(last)" = "PR_CHECKS_EXIT=0" ] || fail "a passing step ended with: $(last)"
grep -qE '^===== rustfmt: [0-9a-f]+ [0-9]{2}:[0-9]{2}:[0-9]{2} =====$' <<<"$out" || fail "no start line in: $out"
grep -qE '^===== rustfmt: done in [0-9]+s =====$' <<<"$out" || fail "no done line in: $out"

ran 1 rustfmt
[ "$status" = 1 ] || fail "a failing step exited $status"
[ "$(last)" = "PR_CHECKS_EXIT=1" ] || fail "a failing step ended with: $(last)"
if grep -q 'rustfmt: done' <<<"$out"; then fail "a failing step printed a done line"; fi

printf '#!/bin/sh\nexit 1\n' >scripts/pr-checks-test.sh
chmod +x scripts/pr-checks-test.sh
ran 0 pr-checks-test
[ "$(last)" = "PR_CHECKS_EXIT=1" ] || fail "the pr-checks-test job did not run the tests: $out"
rm scripts/pr-checks-test.sh

# A run that is terminated does not report success.
printf '#!/bin/sh\ntouch "%s/running"\nsleep 2\n' "$tmp" >scripts/test.sh
chmod +x scripts/test.sh
scripts/pr-checks.sh rustfmt >"$tmp/log" 2>&1 &
pid=$!
until [ -e "$tmp/running" ]; do sleep 0.1; done
kill -TERM "$pid"
status=0
wait "$pid" || status=$?
[ "$status" = 143 ] || fail "a terminated run exited $status"
[ "$(tail -n 1 "$tmp/log")" = "PR_CHECKS_EXIT=143" ] || fail "a terminated run ended with: $(tail -n 1 "$tmp/log")"

# --rebased: which of the branch's jobs a rebase onto newer commits of main runs again.
mkdir -p .github/workflows .github/actions/rust-tests
cp "$here/../.github/workflows/ci.yml" .github/workflows/
cp "$here/../.github/actions/rust-tests/action.yml" .github/actions/rust-tests/
git checkout -q -f -B seed "$base"
printf 'one\ntwo\n' >shared.md
git add -A && git commit -qm workflows
base="$(git rev-parse HEAD)"

# commit <branch> <parent> <file>...: a commit on <parent> that appends to those files; prints its id.
commit() {
  local branch="$1" parent="$2" f
  shift 2
  git checkout -q -f -B "$branch" "$parent"
  for f in "$@"; do
    mkdir -p "$(dirname "$f")"
    echo "$branch" >>"$f"
  done
  git add -A && git commit -qm "$branch"
  git rev-parse HEAD
}
# rebase <branch file>... -- <incoming file>...: a branch from the base is tested, main advances, and
# the branch is rebased onto it. Leaves the tested commit in `tested`.
rebase() {
  local mine=()
  while [ "$1" != -- ]; do mine+=("$1"); shift; done
  shift
  tested="$(commit branch "$base" "${mine[@]}")"
  git update-ref refs/remotes/origin/main "$(commit main "$base" "$@")"
  git checkout -q -f branch
  git rebase -q origin/main
  passed "$tested"
}
# The record of the commits the checks passed on.
record="$(git rev-parse --git-common-dir)/pidroid-pr-checks-passed"
record="$(realpath -m "$record")"
passed() { echo "$1" >>"$record"; }
recorded() { [ -e "$record" ] && grep -qx "$(git rev-parse "$1")" "$record"; }
# reruns <expected rerun> <expected kept> <case>
reruns() {
  local out got
  out="$(scripts/pr-checks.sh --list --rebased "$tested")" || fail "$3: exit $?: $out"
  got="$(sed -n 's/^rerun: //p' <<<"$out") / $(sed -n 's/^kept: //p' <<<"$out")"
  [ "$got" = "$1 / $2" ] || fail "$3: got '$got', want '$1 / $2': $out"
}
# full <reason> <case>
full() {
  local out
  out="$(scripts/pr-checks.sh --list --rebased "$tested")" || fail "$2: exit $?: $out"
  grep -qF "full run: $1" <<<"$out" || fail "$2: no 'full run: $1' in: $out"
  grep -qx 'kept: none' <<<"$out" || fail "$2: kept something: $out"
  if grep -qx 'rerun: none' <<<"$out"; then fail "$2: reran nothing: $out"; fi
}

lib=core/pidroid-core/src/lib.rs
rebase $lib -- docs/a.md .tickets/pid-1.md README.md
reruns none "rustfmt rust" "onto documents"
status=0
out="$(scripts/pr-checks.sh --rebased "$tested" 2>&1)" || status=$?
[ "$status" = 0 ] || fail "a run with nothing to rerun exited $status: $out"
[ "$(last)" = "PR_CHECKS_EXIT=0" ] || fail "a run with nothing to rerun ended with: $(last)"
grep -qx 'kept: rustfmt rust' <<<"$out" || fail "a run did not say what it keeps: $out"
recorded HEAD || fail "a passing --rebased run did not record its commit"
rebase $lib -- ui/lib/a.dart
reruns none "rustfmt rust" "a core branch onto a ui change"
rebase $lib -- core/pidroid-core/src/other.rs
reruns "rustfmt rust" none "a core branch onto a core change"
rebase $lib -- runtime-js/src/host.ts
reruns rust rustfmt "a core branch onto a runtime-js change"
rebase $lib -- ui/test/fixtures/surfaces/a.json
reruns rust rustfmt "onto a UI fixture the Rust tests read"
rebase $lib -- ui/android/app/build.gradle.kts
reruns rust rustfmt "onto the Gradle file the Rust tests read"
rebase ui/lib/a.dart -- core/schema/tests/a2ui/fixtures/a.json
reruns flutter none "a ui branch onto a fixture the Dart tests read"
rebase ui/lib/a.dart -- core/pidroid-core/src/other.rs
reruns none flutter "a ui branch onto a core change"
rebase ui/android/A.kt -- core/schema/device-sources.json
reruns kotlin none "a Kotlin branch onto the device declaration"
rebase $lib runtime-js/test/a.test.mjs -- ui/lib/a.dart
reruns "runtime-js flutter" "rustfmt rust" "a core and runtime-js branch onto a file the JS tests read"
rebase runtime-js/test/a.test.mjs -- .agents/skills/tickets/SKILL.md
reruns runtime-js flutter "onto the skill a JS test looks for"

rebase ui/android/A.kt -- ui/lib/a.dart
reruns kotlin none "a Kotlin branch onto the Dart app, which the Robolectric run compiles"

# A branch that moved a file main then edited: the edit lands at the new path.
git checkout -q -f -B seed "$base"
mkdir -p docs
printf 'a\nb\nc\nd\ne\n' >docs/prompt.md
git add -A && git commit -qm prompt
docs_base="$(git rev-parse HEAD)"
git checkout -q -B branch
mkdir -p "$(dirname $lib)"
git mv docs/prompt.md core/pidroid-core/src/prompt.md
git commit -qm move
tested="$(git rev-parse HEAD)"
git checkout -q -B main "$docs_base"
echo f >>docs/prompt.md
git commit -qam edit
git update-ref refs/remotes/origin/main HEAD
git checkout -q branch
git rebase -q origin/main
passed "$tested"
reruns "rustfmt rust" none "a moved file that main edited"

# Only a commit a run passed on is trusted.
rebase $lib -- docs/a.md
rm "$record"
full "no passing run recorded for $tested" "a commit no run passed on"

# What records a commit: a passing run of all the branch's jobs on a clean tree. This branch needs none.
git update-ref refs/remotes/origin/main "$base"
commit branch "$base" docs/b.md >/dev/null
scripts/pr-checks.sh >/dev/null 2>&1 || fail "a run with no jobs failed"
recorded HEAD || fail "a passing run did not record its commit"
rm "$record"
echo x >untracked
scripts/pr-checks.sh >/dev/null 2>&1 || fail "a run on a dirty tree failed"
if recorded HEAD; then fail "a run on a dirty tree recorded its commit"; fi
rm untracked
ran 0 rustfmt
git checkout -q scripts/test.sh
if recorded HEAD; then fail "a run of one job recorded its commit"; fi
commit branch "$base" $lib >/dev/null
printf '#!/bin/sh\nexit 1\n' >scripts/test.sh
git commit -qam failing
if scripts/pr-checks.sh >/dev/null 2>&1; then fail "the failing run passed"; fi
if recorded HEAD; then fail "a failing run recorded its commit"; fi

for f in scripts/test.sh mise.toml mise.lock LICENSE scripts/tk; do
  rebase $lib -- "$f"
  full "incoming $f" "onto $f"
done

rebase $lib -- docs/a.md
echo more >>$lib
git commit -qam more
full "HEAD is not a clean rebase" "a commit after the rebase"

rebase $lib -- docs/a.md
echo more >>$lib
full "uncommitted changes" "a dirty tree"
git checkout -q -- $lib
echo more >new-file
full "uncommitted changes" "an untracked file"
rm new-file

tested=no-such-commit
full "no commit no-such-commit" "an unknown commit"

# Both sides change one line, and the rebase is resolved by hand.
git checkout -q -f -B branch "$base"
sed -i 's/two/branch/' shared.md
mkdir -p "$(dirname $lib)"
echo branch >>$lib
git add -A && git commit -qm branch
tested="$(git rev-parse HEAD)"
passed "$tested"
git checkout -q -f -B main "$base"
sed -i 's/two/main/' shared.md
git commit -qam main
git update-ref refs/remotes/origin/main HEAD
git checkout -q -f branch
if git rebase -q origin/main >/dev/null 2>&1; then fail "the conflict case did not conflict"; fi
printf 'one\nboth\n' >shared.md
git add shared.md
GIT_EDITOR=true git rebase --continue >/dev/null
full "conflicts" "a resolved conflict"

if scripts/pr-checks.sh --rebased >/dev/null 2>&1; then fail "--rebased without a commit passed"; fi

echo "pr-checks: all checks passed"
