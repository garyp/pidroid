# What's new Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** A "What's new" screen that opens after an update, fed by a changelog written at release time.

**Architecture:** `docs/CHANGELOG.md` is copied into the APK's assets like Known limits. The Android host remembers
the last `versionName` it ran and tells the shell whether to open the page. The release workflow takes its GitHub
notes from the same file.

**Tech Stack:** Flutter, Kotlin, Pigeon, bash, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-12-24-whats-new-changelog-design.md`

## Global Constraints

- Headings: `## <versionName>`, then `### For you`, `### For the agent`, `### Internal`; empty sections omitted.
- The only entry written here is `## 2.0.0` (first release). The next release's entry is written when it is cut.
- Title "What's new"; About tile subtitle "Changes in each version".
- Rendered with `SafeMarkdown`; no `openLink`. No new dependencies.

## Review Focus

- Cold start from a notification tap after an update: goes to the conversation, What's new stays pending (Task 3).
- Fresh install: nothing opens (Task 3).
- The host call fails: the app starts normally (Task 3).
- A version with no entry, or `2.1.0` against a `2.1.01` heading: the release fails (Task 1).

---

### Task 1: Changelog file and release process

**Files:** Create `docs/CHANGELOG.md`, `scripts/changelog-section.sh`, `scripts/changelog-section-test.sh`. Modify
`.github/workflows/release.yml`, `docs/release/checklist.md`, `AGENTS.md`, `README.md` (Releases), `scripts/test.sh`
(run the test where `release-check-test.sh` runs).

**Interfaces:** Produces `scripts/changelog-section.sh <version> [file]`: prints the body under the exact line
`## <version>` up to the next `## `; exit 1 with a message on stderr when the heading is missing or its body is blank.

- [ ] Test script: a fixture with `## 2.1.01`, `## 2.1.0`, `## 2.0.0` prints only 2.1.0's body for `2.1.0`; `9.9.9`,
  a blank entry and no argument exit non-zero. Run it; it fails (no script).
- [ ] Write the script; the test passes.
- [ ] `release.yml`: in the `version` job's Decide step, when `publish=true`, run the script and fail if it does. In
  the GitHub Release step, `notes.md` = the section, a blank line, then the SHA-256 lines; drop `--generate-notes`.
- [ ] Checklist section 1: an item "**Changelog (release-blocking).**": summarize everything since the last `v*` tag
  (`git log <tag>..origin/main`, the merged PRs) into `## <version>` in `docs/CHANGELOG.md`, per the three sections,
  no commit or PR list; bundled versions under Internal; copy to `ui/assets/about/changelog.md` with
  `node scripts/gen-notices.mjs`; the owner reviews it in the version PR. Say that a `versionName` already on `main`
  and unreleased gets its entry the same way, then a manual run with `publish`. Update section 2's notes wording.
- [ ] `AGENTS.md`: a short owner rule dated 2026-12-24: the changelog is written only when a release is cut, never
  per PR; see the checklist. Commit.

### Task 2: The screen

**Files:** Create `ui/lib/settings/whats_new_page.dart`, `ui/assets/about/changelog.md`. Modify
`scripts/gen-notices.mjs`, `ui/pubspec.yaml`, `ui/lib/settings/about_page.dart`. Test `ui/test/about_page_test.dart`.

**Interfaces:** Produces `const changelogAsset = 'assets/about/changelog.md'` and
`WhatsNewPage({super.key, AssetBundle? bundle})`.

- [ ] Tests: `whats_new_shows_bundled_changelog` (tap "What's new" in About; `WhatsNewPage`, one `SafeMarkdown`,
  text "2.0.0"); `bundled_changelog_is_current` (asset file equals `../docs/CHANGELOG.md`). Run; they fail.
- [ ] Page like `KnownLimitsPage` (error: "What's new could not be read: …"), About tile above Known limits, asset
  in pubspec, a third `outputs` entry in `gen-notices.mjs` (and its header comment).
- [ ] `flutter test test/about_page_test.dart` passes. Commit.

### Task 3: Open after an update

**Files:** Create `ui/android/app/src/main/java/app/pidroid/WhatsNew.kt`,
`ui/android/app/src/test/java/app/pidroid/WhatsNewTest.kt`. Modify `ui/pigeons/host.dart` (regenerate both outputs),
`HostChannel.kt`, `ui/lib/host.dart`, `ui/lib/shell.dart`, `ui/test/fake_host.dart`. Test `ui/test/shell_test.dart`.

**Interfaces:** `WhatsNew.shouldShow(seen: String?, current: String, firstInstall: Long, lastUpdate: Long): Boolean`;
Pigeon and `Host`: `bool takeWhatsNew()` / `Future<bool> takeWhatsNew()`, true once per new `versionName`;
`FakeHost.nextWhatsNew = false`.

- [ ] JUnit: `seen == current` false; `seen != current` true; `seen == null` true iff `firstInstall != lastUpdate`.
  Run `./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 :app:testDebugUnitTest --tests
  app.pidroid.WhatsNewTest`; it fails.
- [ ] Implement it, and `takeWhatsNew` storing `versionName` in `SharedPreferences("whats_new")` under `seen`.
- [ ] Widget tests: true opens `WhatsNewPage` and Back returns to Home; false opens nothing; with
  `pendingRoute = 'inbox'` the Inbox shows and `takeWhatsNew` is not called; a thrown `HostError` leaves Home.
- [ ] Shell: after `takeRoute` answers `null` (or fails), call `takeWhatsNew` and push the page if true and mounted.
- [ ] `flutter test`, the Kotlin test, `flutter analyze` pass. Commit, closing `pid-nrz8`.
