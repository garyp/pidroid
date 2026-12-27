#!/usr/bin/env bash
# Tests of scripts/release-decide.sh, against a local origin and a fake `gh` that lists the drafts.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_CONFIG_GLOBAL="$tmp/gitconfig" GIT_CONFIG_NOSYSTEM=1
git config --global user.name test
git config --global user.email test@example.com
git config --global init.defaultBranch main
git config --global maintenance.auto false

fail() { echo "FAIL: release-decide: $*" >&2; exit 1; }

mkdir "$tmp/bin"
# Prints the drafts' commits, as the script's --jq would.
# shellcheck disable=SC2016
printf '%s\n' '#!/usr/bin/env bash' '[ ! -e "$DRAFTS.fails" ] && cat "$DRAFTS"' >"$tmp/bin/gh"
chmod +x "$tmp/bin/gh"
export PATH="$tmp/bin:$PATH" DRAFTS="$tmp/drafts"
: >"$DRAFTS"

git init -q --bare "$tmp/origin"
git init -q "$tmp/repo"
cd "$tmp/repo"
git remote add origin "$tmp/origin"
mkdir -p scripts docs .github/workflows ui/android/app
cp "$here/release-decide.sh" "$here/changelog-section.sh" scripts/
gradle=ui/android/app/build.gradle.kts

commit() { git add -A && git commit -q --allow-empty -m "$1" && git rev-parse HEAD; }
set_version() { # $1 version, $2 = no-entry to leave the changelog alone
  printf '        versionName = "%s"\n' "$1" >"$gradle"
  [ "${2:-}" = no-entry ] || printf '## %s\n\n- entry\n\n' "$1" >>docs/CHANGELOG.md
}

echo 'on: push' >.github/workflows/release.yml
set_version 1.0.0
first="$(commit 1.0.0)"
git tag v1.0.0
set_version 1.1.0
bump="$(commit 1.1.0)"
echo next >feature
main="$(commit "the next release's work")"
git checkout -q -b fix "$bump"
echo fix >fix
fix="$(commit fix)"
echo fix2 >fix
fix2="$(commit "second fix")"
git checkout -q -b other-fix "$bump"
other="$(commit "a fix that lacks the first one")"
git checkout -q -b before "$first"
before="$(commit "not from the release")"
git checkout -q -b renamed "$bump"
set_version 1.1.1
renamed="$(commit 1.1.1)"
git checkout -q -b no-entry "$bump"
: >docs/CHANGELOG.md
no_entry="$(commit "no changelog entry")"
git checkout -q -b workflows "$bump"
echo 'on: pull_request' >.github/workflows/release.yml
workflows="$(commit "other workflow files")"
# A pull request's commit: the object is here, but no branch holds it.
git checkout -q --detach "$bump"
pull="$(commit "from a fork")"
git push -q origin --all
git push -q origin v1.0.0 "$pull:refs/pull/1/head"
git checkout -q main
git fetch -q origin

# Runs the script with the given variables; its outputs land in $out, its messages in $log.
out="$tmp/out" log="$tmp/log"
decide() {
  : >"$out"
  env EVENT=workflow_dispatch BEFORE= PUBLISH=false COMMIT= GITHUB_REF=refs/heads/main GITHUB_SHA="$(git rev-parse HEAD)" \
    GITHUB_REPOSITORY=o/r GITHUB_OUTPUT="$out" GITHUB_STEP_SUMMARY=/dev/null "$@" bash scripts/release-decide.sh >"$log" 2>&1
}
accepts() { # $1 what, $2 expected "name build publish commit", then variables
  local what="$1" want="$2" got
  shift 2
  decide "$@" || fail "$what: refused: $(cat "$log")"
  got="$(sed 's/^[a-z]*=//' "$out" | paste -sd' ')"
  [ "$got" = "$want" ] || fail "$what: got '$got', not '$want'"
}
refuses() { # $1 what, $2 text of the message, then variables
  local what="$1" text="$2"
  shift 2
  if decide "$@"; then fail "$what: accepted"; fi
  grep -qF -- "$text" "$log" || fail "$what: refused for another reason: $(cat "$log")"
  [ ! -s "$out" ] || fail "$what: wrote outputs"
}

# A push to main.
accepts "a push that bumps the version" "1.1.0 true true $main" EVENT=push BEFORE="$first"
accepts "a push that does not" "1.1.0 false false $main" EVENT=push BEFORE="$bump"
accepts "a push after an unknown commit" "1.1.0 true true $main" EVENT=push BEFORE=0000000000000000000000000000000000000000

# A manual run of a branch.
accepts "a build without a release" "1.1.0 true false $main"
accepts "the same from a branch" "1.1.0 true false $main" GITHUB_REF=refs/heads/x
accepts "a draft of main" "1.1.0 true true $main" PUBLISH=true
refuses "a draft of another ref" "run it on main" PUBLISH=true GITHUB_REF=refs/heads/x

# A manual run of a chosen commit.
accepts "a fix, with no draft" "1.1.0 true true $fix" PUBLISH=true COMMIT="$fix"
accepts "the released commit again" "1.1.0 true true $bump" PUBLISH=true COMMIT="$bump"
refuses "a commit without publish" "needs publish" COMMIT="$fix"
refuses "a commit from another ref" "run it on main" PUBLISH=true COMMIT="$fix" GITHUB_REF=refs/heads/x
# shellcheck disable=SC2016
for bad in fix "${fix:0:12}" refs/pull/1/head "$fix^" '$(touch pwned)' "--all" "$fix
$fix"; do
  refuses "the commit '$bad'" "not a full commit SHA" PUBLISH=true COMMIT="$bad"
done
[ ! -e pwned ] || fail "the input was run"
refuses "a pull request's commit" "on no branch" PUBLISH=true COMMIT="$pull"
refuses "an unknown commit" "on no branch" PUBLISH=true COMMIT=1111111111111111111111111111111111111111
refuses "a released version" "already released" PUBLISH=true COMMIT="$before"
refuses "a version main never had" "no commit of main sets versionName 1.1.1" PUBLISH=true COMMIT="$renamed"
refuses "no changelog entry" "no entry for 1.1.0" PUBLISH=true COMMIT="$no_entry"
refuses "other workflow files" ".github/workflows differs" PUBLISH=true COMMIT="$workflows"

# With a draft, the commit keeps what the draft has.
echo "$fix" >"$DRAFTS"
accepts "a second fix" "1.1.0 true true $fix2" PUBLISH=true COMMIT="$fix2"
refuses "a fix without the first" "does not descend from $fix" PUBLISH=true COMMIT="$other"
touch "$DRAFTS.fails"
refuses "drafts that cannot be listed" "cannot list the drafts" PUBLISH=true COMMIT="$fix2"
rm "$DRAFTS.fails"
: >"$DRAFTS"

# Same version, not from the release: a branch that sets it on its own.
git checkout -q before
set_version 1.1.0
alone="$(commit "1.1.0 on its own")"
git push -q origin before
git checkout -q main
refuses "a commit beside the release" "does not descend from $bump" PUBLISH=true COMMIT="$alone"

# main has moved to the next version.
set_version 1.2.0
commit 1.2.0 >/dev/null
git push -q origin main
accepts "a fix after the next bump" "1.1.0 true true $fix" PUBLISH=true COMMIT="$fix"
set_version 1.3.0 no-entry
commit 1.3.0 >/dev/null
refuses "main without a changelog entry" "no entry for 1.3.0" PUBLISH=true
printf 'versionName = "1.3"\n' >"$gradle"
commit 1.3 >/dev/null
refuses "a malformed version" "no versionName" PUBLISH=true
echo "release-decide: ok"
