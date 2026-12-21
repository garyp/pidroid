---
id: pid-4lju
status: open
deps: []
links: [pid-oy3b, pid-3tog]
created: 2026-12-21T14:22:23Z
type: task
priority: 1
parent: pid-ao7l
tags: [release-ci, android, tooling]
---
# Release APK workflow

A workflow (.github/workflows/release.yml) that builds the signed arm64 release APK and publishes it. Inspired by v1's build-apk.yml (5e46ce7a), updated.

- Triggers: push of a tag v*.*.*, and workflow_dispatch (builds and uploads an artifact, no GitHub Release; useful for a test build).
- One ubuntu-latest job, environment 'release' (the secrets from the keystore ticket). Toolchains from the repo's own pins: jdx/mise-action for Flutter, cargo-ndk and the Android SDK tools (mise.toml, mise.lock), rust-toolchain.toml for Rust, actions/setup-java (Temurin; match the JDK AGP needs), gradle/actions/setup-gradle for Gradle caching, Swatinem/rust-cache. Check the current major versions of each action when writing it. Free disk space first if the build needs it (v1 did: the runner has ~14 GB free).
- Anytype bridge client: build it with scripts/anytype-client.sh (public source, cache ~/.cache/pidroid-anytype keyed on its pinned SHA), or read it from GitHub Packages (-Ppidroid.anytypeGithubPackages=true, ui/android/settings.gradle.kts; needs the package to grant this repo read access). Pick the simpler one that works.
- Build as docs/release/checklist.md section 2 does: flutter build apk --release --config-only, then ./gradlew :app:assembleRelease :app:assembleDebug with -Ppidroid.versionCode. Fail if the tag doesn't match versionName (build.gradle.kts). versionCode is 20000 + n (Decision 32; 20001 is the emulator update test's): choose how the workflow derives n (e.g. from versionName or a workflow input) and record it.
- Run scripts/release-check.sh --control <debug apk> <release apk> with PIDROID_RELEASE_CERT_SHA256 set from RELEASE_CERT_SHA256 once committed.
- On a tag: create the GitHub Release (gh release create, or softprops/action-gh-release), attach pidroid-<version>.apk, put the APK's SHA-256 and the certificate fingerprint in the notes, plus generated notes. Upload the unstripped .so files as a 90-day workflow artifact (checklist 'Symbols').
- Minimal permissions (contents: write on the release job only); a concurrency group per ref; no fast-suite gate in front (tests are separate and run on demand).
- Leave out of CI: SIWC (unset, so compiled out), PIDROID_MCP_CIMD_URL (unset).

## Acceptance Criteria

workflow_dispatch on main produces a signed app-release.apk that passes release-check; a v* tag creates a GitHub Release with the APK.


## Notes

**2026-12-21T16:54:42Z**

A manual run (push trigger on the branch) built and signed the arm64 APK in 59 min cold (53 min Gradle on the 2-vCPU private-repo runner) and passed release-check with the release certificate e515cb20…2d62. The tag path (GitHub Release) runs first at v2.0.0: tags can't be pushed from a cloud session. A tag run can't use branch caches, so the first one is cold.

**2026-12-21T18:01:44Z**

Owner (2026-12-21): releases come from merging a versionName bump into main, so they can be done from a phone; no tag push. A push to main that changes versionName (build.gradle.kts) to one with no v<versionName> tag builds, tags and publishes. A manual run builds an artifact; with publish=true on main it releases the current versionName if it has none (the first release, 2.0.0, and retries). Acceptance now: the publish path has run once (2.0.0 via a manual run with publish on main).

**2026-12-21T18:45:14Z**

Second build at 8ef7df3 (run 50863465162) passed in 27 min with warm caches.
