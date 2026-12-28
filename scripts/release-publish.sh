#!/usr/bin/env bash
# Publishes the draft release of a version (.github/workflows/publish-release.yml), which creates its
# v<version> tag (docs/release/checklist.md). Runs in a full clone of the repository. Reads, from the
# environment:
#   VERSION                 x.y.z
#   COMMIT                  the full SHA the release was tested on
#   GITHUB_REPOSITORY, GH_TOKEN (may write releases)
#   GITHUB_STEP_SUMMARY
# It publishes only the one draft of v<version> that is of COMMIT, has its APK and symbols, holds
# COMMIT's changelog entry as its notes, has no v<version> tag yet and is newer than every published release.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"

fail() { echo "::error::$*"; exit 1; }

[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "the version input is not x.y.z"
[[ "$COMMIT" =~ ^[0-9a-f]{40}$ ]] || fail "the commit input is not a full commit SHA"
repo="repos/$GITHUB_REPOSITORY/releases"

releases="$(gh api --paginate "$repo" --jq '.[] | @json')" || fail "cannot list the releases"
drafts="$(jq -s -c --arg tag "v$VERSION" '[.[] | select(.draft and .tag_name == $tag)]' <<<"$releases")"
count="$(jq length <<<"$drafts")"
[ "$count" = 1 ] || fail "$count drafts of v$VERSION, expected one"
draft="$(jq -c '.[0]' <<<"$drafts")"

target="$(jq -r .target_commitish <<<"$draft")"
[ "$target" = "$COMMIT" ] || fail "the draft is of $target, not $COMMIT"
for file in "pidroid-$VERSION.apk" "pidroid-$VERSION-symbols.zip"; do
  jq -e --arg f "$file" 'any(.assets[]; .name == $f and .state == "uploaded")' <<<"$draft" >/dev/null ||
    fail "the draft lacks $file"
done

# A tag that exists decides what the release points at, whatever the draft's target says.
found=0
git ls-remote --exit-code --tags origin "refs/tags/v$VERSION" >/dev/null || found=$?
[ "$found" = 2 ] || fail "the tag v$VERSION exists, or cannot be checked (ls-remote exit $found)"

# Obtainium offers the latest release, so an older version is never published after a newer one.
newest="$({ jq -r 'select(.draft | not) | .tag_name | ltrimstr("v")' <<<"$releases"; echo "$VERSION"; } |
  sort -V | tail -1)"
[ "$newest" = "$VERSION" ] || fail "v$newest is already published and is newer than v$VERSION"

notes="$(git show "$COMMIT:docs/CHANGELOG.md" | "$here/changelog-section.sh" "$VERSION" /dev/stdin)"
body="$(jq -r .body <<<"$draft" | tr -d '\r')"
[[ "$body" == "$notes"$'\n\nAPK SHA-256: '* ]] || fail "the draft's notes are not the changelog entry of $COMMIT"

id="$(jq -r .id <<<"$draft")"
gh api -X PATCH "$repo/$id" -F draft=false -f make_latest=true >/dev/null ||
  fail "GitHub refused to publish release $id (docs/release/checklist.md, Publish)"
echo "published v$VERSION from $COMMIT" >>"$GITHUB_STEP_SUMMARY"
