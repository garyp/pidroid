# Plan: version details of PiDroid's own code (pid-9r3c)

Implements build step 2 of `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md`
(sections 3 and 4). No pull request button or patch share.

Each task is test first: write the test, see it fail, implement, see it pass, commit.

1. `jsbuild/history.rs`: `detail(root, id)` (release, changes newest first, whole-version files, move state),
   `file_diff(root, id, commit, path)` through `ext/proposal.rs` `diff_detail` one file at a time,
   `changed_in_update(root, tip)`. Tests build commits with `test_git`.
2. `UpdateNotice::Applied.tip` (optional in the stored record) so the Inbox finds the carried version;
   `UiNotice.js_version` and the count line.
3. UI API `js_version`, `js_file_diff`; regenerate frb.
4. `VersionPage` and `FileDiffPage`; the list tap opens them, and "Use this version" / "Try again" move there.
   The notice card gets "See the changes". Widget tests.

The release is read from `versionName` in `ui/android/app/build.gradle.kts` at the base commit.
