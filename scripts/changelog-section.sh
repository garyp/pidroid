#!/usr/bin/env bash
# Prints one version's entry of docs/CHANGELOG.md (the body under its exact `## <version>` heading), for the GitHub
# release notes. Fails when the version has no entry or an empty one.
#   scripts/changelog-section.sh <version> [changelog]
set -euo pipefail
version="${1:?usage: changelog-section.sh <version> [changelog]}"
log="${2:-$(cd "$(dirname "$0")/.." && pwd)/docs/CHANGELOG.md}"
# The substitution drops trailing blank lines; sed drops the leading ones.
body="$(awk -v heading="## $version" '$0 == heading { found = 1; next } /^## / { found = 0 } found' "$log" |
  sed '/./,$!d')"
if [ -z "$body" ]; then
  echo "changelog-section: $log has no entry for $version (docs/release/checklist.md, Changelog)" >&2
  exit 1
fi
printf '%s\n' "$body"
