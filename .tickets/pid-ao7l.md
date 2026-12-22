---
id: pid-ao7l
status: open
deps: []
links: [pid-ey4s, pid-mdh3]
created: 2026-12-21T14:21:56Z
type: epic
priority: 1
tags: [release-ci, tooling, android]
---
# Release builds from GitHub Actions

Ship PiDroid 2.0.0 as a signed release APK built by GitHub Actions, with lean PR checks alongside. Tag: release-ci.

Owner (2026-12-21):
- Release builds run in GitHub Actions; the release keystore is a GitHub Actions secret (owner creates it). It still never enters the repo or a Claude cloud session.
- PiDroid is single-user (the owner) for now: stay lean, follow modern Android practice, don't over-engineer. Assumptions that wouldn't suit a broadly used app are fine.
- Keep Actions minutes down (the repo is private): expensive tests (full scripts/test.sh, the Android build, emulator journeys) run on demand, not on every PR push.
- Take inspiration from the PiDroid v1 workflows (.github/workflows at 5e46ce7a: ci.yml, _fast-suite.yml, android-build.yml, build-apk.yml), but update them where there's a better way now.
- For 2.0.0: no Sign in with ChatGPT, no MCP CIMD document, no security policy or vulnerability channel (add one, with a license, before a wider release). Pixel items 38, 39, 39a and 40 run after the release unless one blocks building the APK.
- Release-to-release updates keep data from now on (AGENTS.md 'Data compatibility'); dev builds may still break formats.

## Acceptance Criteria

v2.0.0 is a GitHub Release with an APK signed by the release key, built by a workflow; PRs get a cheap CI check.

