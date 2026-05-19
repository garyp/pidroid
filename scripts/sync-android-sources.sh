#!/usr/bin/env bash
# sync-android-sources.sh
#
# Copies tracked custom Android sources from src-tauri/android/ into the
# gitignored src-tauri/gen/android/ tree that Tauri builds from.
#
# Run this:
#   - After `tauri android init` (which regenerates gen/ from scratch)
#   - As a beforeDevCommand / beforeBuildCommand step for Android builds
#
# The src-tauri/android/ directory is the SOURCE OF TRUTH for all custom
# files (non-generated Kotlin classes, AndroidManifest.xml additions, res/).
# Do NOT edit files in gen/ directly — edit the shadow in src-tauri/android/.
#
# Usage:
#   ./scripts/sync-android-sources.sh
#
# Tauri android init regenerates only:
#   - gen/android/app/src/main/java/app/pidroid/generated/  (DO NOT MODIFY files)
#   - gen/android/buildSrc/
#   - gen/android/app/tauri.build.gradle.kts
#   - gen/android/tauri.settings.gradle
#   - gen/android/app/src/main/assets/tauri.conf.json
#
# It does NOT overwrite:
#   - AndroidManifest.xml
#   - MainActivity.kt (and other non-generated .kt files)
#   - res/ (except what it initially creates)
#   - Any file we add under java/app/pidroid/ outside of generated/

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

SRC="$REPO_ROOT/src-tauri/android"
DST="$REPO_ROOT/src-tauri/gen/android"

if [[ ! -d "$DST" ]]; then
  echo "ERROR: $DST does not exist. Run 'npm run tauri android init' first." >&2
  exit 1
fi

echo "Syncing custom Android sources: $SRC → $DST"

# Copy contents of src-tauri/android/ into gen/android/, merging with existing files.
# rsync trailing slash on SRC means "contents of SRC", not the directory itself.
rsync -av "$SRC/" "$DST/"

echo "Sync complete."
