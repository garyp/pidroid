---
id: pid-a3mv
status: closed
deps: []
links: [pid-74kb]
created: 2026-12-29T17:08:44Z
type: chore
priority: 3
tags: [release-2-6, tooling]
---
# Make the early emulator APK build actually happen

2.5.0 retrospective. The 2.4.0 fix (pid-74kb, docs/agent-memory/early-apk-build.md: start the debug APK build once implementation is finished) was not followed in at least two threads: pid-i1eq and pid-qabj started the build only after review and PR checks (their checklists, 2026-12-28 20:54 and 2026-12-29 00:47 UTC). The reason was not asked. Find out whether building beside the tests in one container really saves time (CPU, disk); then either have a script start the build or drop the note.

## Acceptance Criteria

The time with and without a parallel build is measured, and the note is replaced by a script step or removed.


## Notes

**2026-12-30T10:37:01Z**

Measured 2026-12-30 in a 4-core, 16 GB cloud container: host build warm, no Android build output, one pidroid-core file touched; checks = pr-checks.sh rustfmt rust flutter (29c40eec). One after the other: 1314 s and 1326 s (checks 784/766, APK 530/560); an earlier warm-up run took 1364 s. Both started at once in one checkout: the APK build failed after 9 s, because the checks' npm ci removes node_modules under it. APK started when the checks reach rust-build (PIDROID_JS_BUILT=1): 1115 s and 1130 s (checks 1059/1076, APK ~855), no failures or timeouts; load peak 14 against 6-9, lowest available memory 3.9 GB, lowest free disk 16 GB; the quick tier's tests took ~200 s against ~100 s (1102 passed). Saving about 3.5 min (15%) from two runs of each: enough to say it helps in this case, not to size it precisely. Done as scripts/pr-checks.sh --apk; the early-apk-build memory is removed.
