#!/usr/bin/env bash
# Which parts of a release's test round a later commit makes run again (docs/release/checklist.md).
#
#   scripts/release-retest.sh <tested> [<released>]     # released defaults to HEAD
#
# <tested> is the commit a part of the round passed on. Every changed file is judged by the PR checks' filters
# (scripts/pr-checks.sh --filters), and one this script cannot place reruns everything. The upgrade test and the
# audits run on the released commit whatever this says, so the published build is one that was tested.
#
# The APK carries the whole repository as data (runtime-js/scripts/pack-repo.mjs), so tickets and documents change
# the APK too. No test depends on what they say, so they rerun nothing; files the app or a test reads do.
#
# Prints the files behind each part, the commands, and last `rerun: <parts>` (core, ui, android, emulator), or
# `rerun: documents`, or `rerun: nothing`.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ $# -ge 1 ] && [ $# -le 2 ] || { echo "usage: scripts/release-retest.sh <tested> [<released>]" >&2; exit 2; }
tested="$(git -C "$ROOT" rev-parse --verify -q "$1^{commit}")" || { echo "FAIL: no commit $1" >&2; exit 1; }
released="$(git -C "$ROOT" rev-parse --verify -q "${2:-HEAD}^{commit}")" || { echo "FAIL: no commit $2" >&2; exit 1; }
GRADLE=ui/android/app/build.gradle.kts
PARTS="core ui android emulator"

files="$(git -C "$ROOT" diff --name-only --no-renames "$tested" "$released")"
paths=()
[ -z "$files" ] || mapfile -t paths <<<"$files"
filters=""
[ -z "$files" ] || filters="$("$ROOT/scripts/pr-checks.sh" --filters "${paths[@]}")"

# Whether the only lines of the Gradle file that changed set versionName.
version_only() {
  ! git -C "$ROOT" diff -U0 "$tested" "$released" -- "$GRADLE" |
    sed -n '/^@@/,$p' | grep '^[+-]' | grep -qvE '^[+-][[:space:]]*versionName = "[^"]*"$'
}

# The parts file $1, matching the filters $2, makes run again.
parts_for() {
  local f="$1" groups=" $2 "
  case "$f" in
    "$GRADLE") if version_only; then echo documents; return; fi ;;
    docs/CHANGELOG.md | docs/release/known-limits.md) echo documents; return ;;
    # Toolchain pins: the Rust tests use these tools too, though only the UI checks of a PR watch them.
    mise.toml | mise.lock) echo "$PARTS"; return ;;
    # Test code that nothing else is built from. Fixtures are not: the debug APK's mock holds some.
    ui/test/*) echo ui; return ;;
    # The emulator's mock GitHub imports these.
    runtime-js/test/fixtures/*) ;;
    runtime-js/test/*) echo core; return ;;
  esac
  if [[ "$f" =~ ^core/[^/]+/tests/.*\.rs$ ]]; then
    echo core
  elif [[ "$groups" == *" core "* || "$groups" == *" js "* ]]; then
    echo "$PARTS"
  elif [[ "$groups" == *" ui "* || "$groups" == *" android "* ]]; then
    echo "ui android emulator"
  elif [[ "$f" == .tickets/* || "$f" == .agents/* || "$f" == .claude/* || "$f" == docs/* || ("$f" != */* && "$f" == *.md) ]]; then
    :
  else
    echo "$PARTS"
  fi
}

declare -A why=()
if [ -n "$filters" ]; then
  while IFS=$'\t' read -r path groups; do
    for part in $(parts_for "$path" "$groups"); do
      why[$part]+="  $path"$'\n'
    done
  done <<<"$filters"
fi

summary=()
for part in $PARTS; do
  [ -n "${why[$part]:-}" ] || continue
  summary+=("$part")
  printf '%s, because of:\n%s' "$part" "${why[$part]}"
done

sections=()
[ -z "${why[ui]:-}" ] || sections+=(ui)
[ -z "${why[android]:-}" ] || sections+=(android)
if [ -n "${why[core]:-}" ] && [ "${#sections[@]}" = 2 ]; then
  echo "Run: PIDROID_REQUIRE_AUDIT=1 mise exec -- scripts/test.sh"
else
  [ -z "${why[core]:-}" ] || echo "Run: PIDROID_REQUIRE_AUDIT=1 mise exec -- scripts/test.sh --skip-flutter"
  [ "${#sections[@]}" = 0 ] || echo "Run: mise exec -- scripts/test.sh --only $(IFS=,; echo "${sections[*]}")"
fi
if [ -n "${why[emulator]:-}" ]; then
  echo "Run: mise exec -- scripts/emulator-selftest.sh all"
  echo "Run: mise exec -- scripts/emulator-selftest.sh ui"
fi
if [ -n "${why[documents]:-}" ]; then
  printf 'documents, because of:\n%s' "${why[documents]}"
  echo "Run: scripts/changelog-section-test.sh, and check that the version PR's Flutter CI passed (it renders them)"
  [ "${#summary[@]}" != 0 ] || summary=(documents)
fi
echo "Always, on the released commit: the audits and the upgrade test."
echo "rerun: ${summary[*]:-nothing}"
