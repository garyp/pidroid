# Embed build provenance (commit, build time) in the app and expose it on Diagnostics

**Date:** 2026-07-21
**Status:** Accepted

## Context

A user report (stale-ctx `web_fetch` error, then `fetch` undefined in the
`javascript` tool, then `web_fetch` reporting a `spawn`-related error — a
symptom of the bash/WASI subsystem retired in `7b9f3e4`, months before this
build) took an extended investigation to resolve, because there was no way
to directly answer "is the device actually running the build I think it
is?" from inside the app. The eventual conclusion was that the installed
APK was not actually the build under investigation — but confirming that
required cross-referencing CI build logs, content-hashed chunk names, and
process of elimination, all from outside the app.

Two gaps made this harder than it needed to be:

1. Nothing in the app surfaced which commit it was built from.
2. Android's `versionCode`/`versionName` came straight from
   `tauri.properties` (itself derived from `tauri.conf.json`'s `version`
   field), which does not change between commits. A rebuild of the same
   semantic version installs as a silent no-op update if `versionCode`
   doesn't strictly increase — indistinguishable from "the install did
   nothing" without deeper digging.

## Decision

Embed build provenance at build time, in two places:

- **Web bundle** (`vite.config.ts`): `getGitBuildInfo()` shells out to `git`
  once at config-eval time and exposes the commit SHA (full + short),
  working-tree-dirty flag, and an ISO build timestamp as `define` constants
  (`__PIDROID_BUILD_COMMIT__`, `__PIDROID_BUILD_COMMIT_SHORT__`,
  `__PIDROID_BUILD_DIRTY__`, `__PIDROID_BUILD_TIME__`), declared in
  `src/vite-env.d.ts`. Falls back to `"unknown"` outside a git checkout
  (e.g. a source tarball) rather than failing the build.
  - Surfaced in `DiagnosticsView.tsx`'s new `getBuildInfo()` (its own
    "Build" section, always first, always visible — no probing needed).
  - Logged unconditionally at the two real boot points: `main.tsx` (main
    WebView) and `worker.ts`'s existing `"[pidroid] agent worker started"`
    line (appended, not replacing — Android tests match that string with
    `.includes()`, never full equality). This makes commit + build time
    visible in `adb logcat` without opening the Diagnostics screen.

- **Android APK** (`src-tauri/android/app/build.gradle.kts`, the shadow
  dir): `versionName` becomes `<tauri version>+<short sha>` (e.g.
  `0.2.0+3b51a35`), and `versionCode` becomes seconds-since-epoch at Gradle
  configuration time. One-second resolution means any human/CI-paced rebuild
  (an APK build takes far longer than a second) gets a strictly higher code
  than the last; it fits `Int` until the classic 2038 unix rollover, after
  which it would go negative — acceptable for a debug-build provenance scheme.
  A git-commit-count scheme was rejected: CI's default shallow checkout makes
  `git rev-list --count` return 1 regardless of actual history, so it wouldn't
  be reliably increasing. This makes every build — even a rebuild of the exact
  same commit — install as a real update rather than a silent no-op.

## Consequences

- Answering "is this the build I think it is" is now a Diagnostics-tab tap
  or a `logcat` grep, not a CI-log archaeology exercise.
- `versionName` no longer reads as a clean semantic version in Android
  Settings (`0.2.0+3b51a35` instead of `0.2.0`) — acceptable for an
  internally-distributed debug APK; revisit if this ships to a store
  listing that expects bare semver.
- `versionCode` is no longer meaningfully tied to `tauri.conf.json`'s
  version field. That's intentional: its only job now is "strictly greater
  than the last build," which a human-meaningful scheme can't guarantee
  without extra bookkeeping.

## Rejected alternatives

- **Git commit count as `versionCode`:** wrong on CI's default shallow
  (`fetch-depth: 1`) checkout — would return `1` for every build.
- **A build-number file/counter checked into the repo:** requires every CI
  run to commit back to the repo (or maintain external state) just to bump
  a counter; timestamp-derived `versionCode` gets the same monotonicity
  guarantee with no state to maintain.
