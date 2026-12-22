---
id: pid-r6ba
status: closed
deps: []
links: [pid-3tog]
created: 2026-12-12T00:00:00Z
type: chore
priority: 1
parent: pid-ao7l
external-ref: gh-111
tags: [release-ci, tooling]
---
# PR CI workflow: cheap checks on every PR

Add CI workflows like v1 had (v1's .github/workflows at 5e46ce7a: ci.yml with _fast-suite.yml, android-build.yml). Owner review comment on garyp/pidroid#111.

Scope (owner, 2026-12-21: lean, conservative with minutes, the repo is private):
- .github/workflows/ci.yml on pull_request and push to main; concurrency per ref with cancel-in-progress for PRs; minimal permissions; ubuntu-latest only.
- Path-filtered jobs (dorny/paths-filter, job-level `if:` as v1 did, so a skipped job still reports and can be a required check):
  - runtime-js: npm ci and npm test (runtime-js/).
  - core: cargo fmt --check, then cargo nextest on the workspace, no feature-gated suites (docs/agent-memory/feature-gated-tests.md). Measure the time; if it is too long for every push, run a cheaper subset on PRs and the rest in the manual full-suite workflow.
  - ui: dart format --set-exit-if-changed, flutter analyze, flutter test, and the frb/Pigeon freshness checks if cheap (scripts/test.sh 'ui' section).
- No APK build, Gradle, Robolectric, cargo deny/npm audit or emulator on PRs: those run in the manual full-suite workflow and the release workflow.
- Toolchains from the repo pins: jdx/mise-action (mise.toml, mise.lock), rust-toolchain.toml; caches via Swatinem/rust-cache (save only on main) and the setup actions' own caching. Check current action versions.
- Optional and cheap: Dependabot for github-actions only, monthly.
