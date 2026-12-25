# Shorter release Implementation Plan (pid-puys)

**Goal:** A release waits for less: tests run while the release builds, are not repeated for a version bump, and the
upgrade test starts from the last release's builds.

**Design:** owner-approved on 2026-12-24 (ticket pid-puys).

## Decisions

- **Draft already there.** A release run replaces any draft of its `v<versionName>`: a draft holds only what the run
  generates and the known limits, which are added from a file. A published release has a tag, which stops the run.
  Drafts are found in the releases list; `releases/tags/<tag>` answers published releases only
  (github/rest-api-description, `api.github.com.json`, "List releases" and "Get a release by tag name").
- **The draft's target** is the built commit (`--target`), where publishing creates the tag (same file, "Update a
  release": `target_commitish`).
- **Saved APKs** are the unsigned release and the debug APK, kept per version with the commit they were built from.
  A set that is missing, damaged or built from other code than the tag is rebuilt from the tag.
- **Previous release:** the highest `v*` tag older than this checkout's `versionName`, so a rerun after publishing
  still tests old to new.
- **Proof of the update:** the new release has to open What's new, which needs a new `versionName`. A checkout that
  differs from the tag of its own `versionName` is refused until the version is bumped.
- **Upgrade test runs on the released commit** even when the suite is skipped: it is short and tests the version bump.

## Tasks

- [x] `scripts/emulator-release.sh`: upgrade test, `--save <version>`, re-signing; carry PR #192's two fixes.
- [x] `.github/workflows/release.yml`: draft release, replacing an older draft.
- [x] `docs/release/checklist.md`, `README.md`, `ui/android/README.md`, `build.gradle.kts` comment.
- [x] Verify: the audits alone; the upgrade test from v2.1.0 on run.cloud, before and after a version bump.
