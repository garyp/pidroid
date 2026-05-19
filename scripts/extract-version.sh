#!/usr/bin/env bash
# Reads the version from package.json.
# For tagged releases: asserts that GITHUB_REF_NAME matches the package.json version.
# In both cases, prints the bare version string (e.g. "0.1.0") to stdout.
set -euo pipefail

PKG_VERSION=$(node -e "console.log(require('./package.json').version)")

# If running in a tag context, validate the tag matches package.json
TAG="${GITHUB_REF_NAME:-}"
if [[ -n "$TAG" && "$TAG" == v* ]]; then
  EXPECTED="v${PKG_VERSION}"
  if [[ "$TAG" != "$EXPECTED" ]]; then
    echo "Tag $TAG does not match package.json version $PKG_VERSION (expected: $EXPECTED)" >&2
    exit 1
  fi
fi

echo "$PKG_VERSION"
