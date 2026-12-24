#!/usr/bin/env bash
# Tests of scripts/changelog-section.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
log="$tmp/CHANGELOG.md"
printf '%s\n' '# Changelog' '' '## 2.1.01' '' 'other' '' '## 2.2.0' '' '## 2.1.0' '' '### For you' '' '- wanted' '' \
  '## 2.0.0' '' '- first' >"$log"

fail() { echo "FAIL: changelog-section: $*" >&2; exit 1; }

got="$(bash "$here/changelog-section.sh" 2.1.0 "$log")" || fail "2.1.0 refused"
[ "$got" = $'### For you\n\n- wanted' ] || fail "2.1.0 printed: $got"
got="$(bash "$here/changelog-section.sh" 2.0.0 "$log")" || fail "the last entry refused"
[ "$got" = "- first" ] || fail "2.0.0 printed: $got"
for v in 9.9.9 2.1 2.2.0; do # no heading, a prefix of one, a blank entry
  bash "$here/changelog-section.sh" "$v" "$log" >/dev/null 2>&1 && fail "$v accepted"
done
bash "$here/changelog-section.sh" >/dev/null 2>&1 && fail "no version accepted"
# The committed changelog has the first release.
bash "$here/changelog-section.sh" 2.0.0 >/dev/null || fail "docs/CHANGELOG.md has no 2.0.0 entry"
echo "changelog-section: ok"
