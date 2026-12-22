---
id: pid-4lju
status: closed
deps: []
links: [pid-oy3b, pid-3tog]
created: 2026-12-21T14:22:23Z
type: task
priority: 1
parent: pid-ao7l
tags: [release-ci, android, tooling]
---
# Release APK workflow

A workflow (.github/workflows/release.yml) that builds the signed arm64 release APK and publishes it (docs/release/checklist.md section 2).

- Triggers (owner, 2026-12-21: releases from a phone, no tag push): a push to main that changes versionName in ui/android/app/build.gradle.kts to one with no v<versionName> tag builds, tags v<versionName> on the pushed commit and publishes the GitHub Release. workflow_dispatch builds and uploads a 7-day artifact; with publish=true on main it releases the current versionName if it has no release yet (the first release, 2.0.0, and retries).
- Toolchain: the composite action .github/actions/android-toolchain (JDK 21, Node 22, rust-toolchain.toml, mise tools, SDK/NDK, Flutter, caches; third-party actions pinned by SHA). The Anytype client comes from GitHub Packages with the workflow token.
- Signing: the `release` environment's secrets (PIDROID_KEYSTORE_BASE64, PIDROID_KEYSTORE_PASSWORD, PIDROID_KEY_PASSWORD) and its variable PIDROID_KEY_ALIAS. versionCode is derived from versionName (major*10000 + minor*100 + patch).
- Checks: scripts/release-check.sh on the arm64 release APK, against the committed RELEASE_CERT_SHA256 (no debug control build: owner, 2026-12-22).
- The release: pidroid-<version>.apk, pidroid-<version>-symbols.zip and notes with the APK and certificate SHA-256, plus generated notes.
- Minimal permissions (contents: write and packages: read on the build job only); one concurrency group; no test gate in front (tests run separately, on demand).

## Acceptance Criteria

A manual run produces a signed APK that passes release-check (done); the first publish (2.0.0, a manual run with publish on main) creates the GitHub Release with the APK.


## Notes

**2026-12-21T16:54:42Z**

A manual run (push trigger on the branch) built and signed the arm64 APK in 59 min cold (53 min Gradle on the 2-vCPU private-repo runner) and passed release-check with the release certificate e515cb20…2d62. The tag path (GitHub Release) runs first at v2.0.0: tags can't be pushed from a cloud session. A tag run can't use branch caches, so the first one is cold.

**2026-12-21T18:01:44Z**

Owner (2026-12-21): releases come from merging a versionName bump into main, so they can be done from a phone; no tag push. A push to main that changes versionName (build.gradle.kts) to one with no v<versionName> tag builds, tags and publishes. A manual run builds an artifact; with publish=true on main it releases the current versionName if it has none (the first release, 2.0.0, and retries). Acceptance now: the publish path has run once (2.0.0 via a manual run with publish on main).

**2026-12-21T18:45:14Z**

Second build at 8ef7df3 (run 50863465162) passed in 27 min with warm caches.

**2026-12-22T07:57:14Z**

Done: the first publish ran (Release run 50953299291 on main, 2026-12-22) and created the GitHub Release v2.0.0 with the signed APK, the symbols zip and the SHA-256 notes. PR #155 drops the debug control APK from the build and release-check (owner, 2026-12-22).
