#!/usr/bin/env bash
# What a "Release" run (.github/workflows/release.yml) builds, and whether it drafts a release of it.
# Runs in a full clone of the run's own commit. Reads, from the environment:
#   EVENT, BEFORE     the event's name, and for a push the commit that main was at before it
#   PUBLISH, COMMIT   a manual run's inputs; COMMIT, a full SHA, is built instead of the run's own commit
#   GITHUB_*          as GitHub Actions sets them; GH_TOKEN, able to list draft releases, when COMMIT is set
# Writes to $GITHUB_OUTPUT: name (the versionName), build, publish (true or false) and commit.
set -euo pipefail
gradle=ui/android/app/build.gradle.kts

fail() { echo "::error::$*"; exit 1; }
# The versionName in commit $1; empty when that has none or cannot be read.
version_at() { { git show "$1:$gradle" 2>/dev/null || true; } | sed -n 's/^ *versionName = "\(.*\)"$/\1/p'; }

commit="$GITHUB_SHA"
if [ "$EVENT" != push ]; then
  if [ "$PUBLISH" = true ] && [ "$GITHUB_REF" != refs/heads/main ]; then
    fail "publish: run it on main, not $GITHUB_REF (its commit input picks another commit)"
  fi
  if [ -n "$COMMIT" ]; then
    [ "$PUBLISH" = true ] || fail "the commit input needs publish: for a build without a release, run the branch itself"
    [[ "$COMMIT" =~ ^[0-9a-f]{40}$ ]] || fail "the commit input is not a full commit SHA"
    # GitHub serves the commits of forks and pull requests from this repository too: only one on a
    # branch here was pushed by someone who can write to it.
    if [ -z "$(git for-each-ref --contains "$COMMIT" refs/remotes/origin 2>/dev/null)" ]; then
      fail "$COMMIT is on no branch of this repository"
    fi
    commit="$COMMIT"
  fi
fi

name="$(version_at "$commit")"
[[ "$name" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "no versionName x.y.z in $gradle"
released=false
if git ls-remote --exit-code --tags origin "refs/tags/v$name" >/dev/null; then released=true; fi

build=true
publish=false
if [ "$EVENT" = push ]; then
  old="$(version_at "$BEFORE")"
  if [ "$old" != "$name" ] && [ "$released" = false ]; then publish=true; fi
  build="$publish"
  echo "versionName ${old:-?} -> $name; v$name released: $released; publish: $publish" >>"$GITHUB_STEP_SUMMARY"
elif [ "$PUBLISH" = true ]; then
  if [ "$released" = true ]; then fail "v$name is already released: bump versionName in $gradle first"; fi
  publish=true
fi

if [ "$EVENT" != push ] && [ -n "$COMMIT" ]; then
  # The commit continues the release: it holds all of the version's draft, or, without a draft, the
  # commit of main that set this versionName.
  bases="$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases" \
    --jq ".[] | select(.draft and .tag_name == \"v$name\") | .target_commitish")" || fail "cannot list the drafts"
  if [ -z "$bases" ]; then
    for c in $(git log --first-parent --format=%H -G'^ *versionName = ' origin/main -- "$gradle"); do
      if [ "$(version_at "$c")" = "$name" ]; then bases="$c"; break; fi
    done
    [ -n "$bases" ] || fail "no commit of main sets versionName $name"
  fi
  for base in $bases; do
    git merge-base --is-ancestor "$base" "$commit" || fail "$commit does not descend from $base, the release so far"
  done
  # GitHub refuses GITHUB_TOKEN a release of a commit whose workflow files differ from main's (404
  # or 403): creating one takes the Workflows permission, which that token cannot have (REST docs,
  # "Create a release").
  if ! git diff --quiet origin/main "$commit" -- .github/workflows; then
    fail "$commit's .github/workflows differs from main's: commit main's .github on its branch (docs/release/checklist.md)"
  fi
  echo "v$name from $commit" >>"$GITHUB_STEP_SUMMARY"
fi

# A release's notes are its docs/CHANGELOG.md entry: without one, fail before the build.
if [ "$publish" = true ]; then
  git show "$commit:docs/CHANGELOG.md" | scripts/changelog-section.sh "$name" /dev/stdin >/dev/null
fi
{ echo "name=$name"; echo "build=$build"; echo "publish=$publish"; echo "commit=$commit"; } >>"$GITHUB_OUTPUT"
