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

echo "pr-checks: all checks passed"
