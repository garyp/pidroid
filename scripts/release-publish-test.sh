#!/usr/bin/env bash
# Tests of scripts/release-publish.sh, against a local repository and a fake `gh`.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_CONFIG_GLOBAL="$tmp/gitconfig" GIT_CONFIG_NOSYSTEM=1
git config --global user.name test
git config --global user.email test@example.com
git config --global init.defaultBranch main
git config --global maintenance.auto false

fail() { echo "FAIL: release-publish: $*" >&2; exit 1; }

mkdir "$tmp/bin"
# Lists the releases in $RELEASES (a JSON array) and records a PATCH in $PATCHED.
cat >"$tmp/bin/gh" <<'GH'
#!/usr/bin/env bash
case "$*" in
  *"-X PATCH"*) echo "$*" >"$PATCHED" ;;
  *) jq -r '.[] | @json' "$RELEASES" ;;
esac
GH
chmod +x "$tmp/bin/gh"
export PATH="$tmp/bin:$PATH" RELEASES="$tmp/releases.json" PATCHED="$tmp/patched"
export GITHUB_REPOSITORY=o/r GITHUB_STEP_SUMMARY="$tmp/summary"

git init -q "$tmp/repo"
cd "$tmp/repo"
mkdir docs
printf '## 1.1.0\n\n- entry\n\n## 1.0.0\n\n- first\n' >docs/CHANGELOG.md
git add -A && git commit -qm 1.1.0
commit="$(git rev-parse HEAD)"
git init -q --bare "$tmp/origin"
git remote add origin "$tmp/origin"

# The draft of 1.1.0 as the "Release" workflow saves it, with jq filter $1 applied to the list.
releases() {
  jq -n --arg c "$commit" '[
    {id: 2, tag_name: "v1.1.0", draft: true, target_commitish: $c,
     body: "- entry\r\n\r\nAPK SHA-256: `0`",
     assets: [{name: "pidroid-1.1.0.apk", state: "uploaded"},
              {name: "pidroid-1.1.0-symbols.zip", state: "uploaded"}]},
    {id: 1, tag_name: "v1.0.0", draft: false, target_commitish: "main", body: "", assets: []}
  ]' | jq "${1:-.}" >"$RELEASES"
}
publish() { rm -f "$PATCHED"; VERSION="${1:-1.1.0}" COMMIT="${2:-$commit}" bash "$here/release-publish.sh" >"$tmp/out" 2>&1; }
refused() { # $1 what, then publish's arguments
  local what="$1"
  shift
  publish "$@" && fail "$what: accepted"
  [ ! -e "$PATCHED" ] || fail "$what: patched"
}

releases
publish || fail "the good draft refused: $(cat "$tmp/out")"
grep -q 'releases/2 -F draft=false' "$PATCHED" || fail "did not publish release 2"

refused "a bad version" 1.1
refused "a short commit" 1.1.0 abc123
refused "another commit" 1.1.0 0000000000000000000000000000000000000000
refused "no draft" 1.2.0
releases '.[0].draft = false'; refused "already published"
releases '. + [.[0] | .id = 3]'; refused "two drafts"
releases '.[0].assets |= .[:1]'; refused "no symbols"
releases '.[0].assets[0].state = "starter"'; refused "an unfinished APK"
releases '.[0].body = "other notes"'; refused "other notes"
releases '.[1].tag_name = "v1.10.0"'; refused "a newer release is out"
releases '.[0].body += " more"'; publish || fail "text after the checksum heading refused"
releases '.[0].body = "- entry\n\nadded\n\nAPK SHA-256: `0`"'; refused "notes added to the entry"
releases; git push -q origin HEAD:refs/tags/v1.1.0; refused "an existing tag"
echo "release-publish: ok"
