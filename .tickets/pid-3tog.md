---
id: pid-3tog
status: closed
deps: []
links: [pid-r6ba, pid-4lju]
created: 2026-12-21T14:22:39Z
type: task
priority: 2
parent: pid-ao7l
tags: [release-ci, tooling, tests]
---
# Manual full-suite workflow

A workflow_dispatch-only workflow (.github/workflows/full.yml) that runs scripts/test.sh in full, including cargo deny, npm audit, the Android section (Gradle, Robolectric, both x86_64 APKs, the bundle-leak and notices checks) and the feature-gated Rust suites. The owner or an agent runs it before a release or after a risky change; nothing runs it automatically (owner, 2026-12-21: keep Actions minutes down).

- Same toolchain setup as the release workflow (mise-action, setup-gradle, rust-cache); share a composite action or a setup script if the two would otherwise duplicate many steps.
- scripts/test.sh needs PIDROID_MIN_FREE_GB (default 25) of disk; ubuntu-latest has ~14 GB free, so free space first (v1's android-build.yml step) or lower the threshold, and measure.
- Optional input: --from SECTION / --skip-android.
- Emulator journeys stay manual through run.cloud from a session (AGENTS.md 'run.cloud'); not in this workflow.


## Notes

**2026-12-21T16:54:42Z**

Ran on the branch with --only runtime-js,format,ui: passed. The Android section (Gradle, Robolectric, release checks) is not yet tried in Actions; the release workflow builds the same Gradle setup.

**2026-12-21T18:45:14Z**

Verified at 8ef7df3 (run 50863465170): runtime-js and android sections passed in 48 min (Gradle 36 min), including gen-notices --check and the release APK build.
