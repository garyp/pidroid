#!/usr/bin/env bash
# Captures a release's data-directory fixture (Phase 4b Task 5; F15, G22).
#
#   scripts/capture-datadir-fixture.sh [<version>]   (default 2.0.0)
#
# Runs the ignored `capture_release_fixture` test in core/pidroid-core/tests/backup.rs, which
# drives an App on the mock model and fills a fresh data directory and an export, then copies
# them to core/pidroid-core/tests/fixtures/datadir-<version>/ as `data/` and `export.age`.
# Run it on the released commit after every release (docs/release/checklist.md). A later release adds its
# fixture beside the earlier ones and never overwrites one: a released fixture is what that
# release wrote, and the backup tests open it to prove the migrations from it.
# PIDROID_FIXTURE_OVERWRITE=1 re-captures one whose version has no v<version> tag on origin yet.
#
# The fixture holds no real key: the key file is wrapped by the tests' PlainKey and every stored
# credential is a test value. The script refuses a key file that is not PlainKey-wrapped.
set -euo pipefail

version="${1:-2.0.0}"
case "$version" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "capture-datadir-fixture: '$version' is not a version (x.y.z)" >&2; exit 2 ;;
esac

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dest="$repo/core/pidroid-core/tests/fixtures/datadir-$version"
if [ -e "$dest" ]; then
  if [ "${PIDROID_FIXTURE_OVERWRITE:-}" != 1 ]; then
    echo "capture-datadir-fixture: $dest exists; a release's fixture is never overwritten" >&2
    echo "(set PIDROID_FIXTURE_OVERWRITE=1 to re-capture one whose version is not released yet)" >&2
    exit 1
  fi
  # A failed lookup (no network) refuses too: only a version known to be unreleased is re-captured.
  if ! tags="$(git -C "$repo" ls-remote --tags origin "refs/tags/v$version")" || [ -n "$tags" ]; then
    echo "capture-datadir-fixture: v$version is released (or origin's tags could not be read); its fixture is" \
      "never re-captured: migrate its data instead (AGENTS.md, \"Data compatibility\")" >&2
    exit 1
  fi
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cd "$repo/core"
cargo build -p pidroid-codemode --bins
cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks
PIDROID_FIXTURE_DIR="$work/data" PIDROID_FIXTURE_ARCHIVE="$work/export.age" \
  cargo nextest run -p pidroid-core --features test-hooks --test integration \
  --run-ignored only backup::capture_release_fixture

[ -d "$work/data" ] || { echo "capture-datadir-fixture: no data directory captured" >&2; exit 1; }
[ -f "$work/export.age" ] || { echo "capture-datadir-fixture: no export captured" >&2; exit 1; }

# The key file must be PlainKey-wrapped (byte 1 is 0), never a Keystore-wrapped key.
wrap="$(od -An -tu1 -j1 -N1 "$work/data/keys/secret.key" | tr -d ' ')"
if [ "$wrap" != 0 ]; then
  echo "capture-datadir-fixture: keys/secret.key is not PlainKey-wrapped" >&2
  exit 1
fi

rm -rf "$dest"
mkdir -p "$dest/data"
# The lock, the extracted resources, the installed JS base and the bytecode cache are rebuilt from
# the app on open (the export leaves them out too); keep the fixture small.
(cd "$work/data" && tar --exclude=./LOCK --exclude=./vfs/resources --exclude=./js/base --exclude=./js/cache \
  --exclude=./cache -cf - .) |
  (cd "$dest/data" && tar -xf -)
cp "$work/export.age" "$dest/export.age"

echo "captured $dest ($(du -sh "$dest" | cut -f1))"
