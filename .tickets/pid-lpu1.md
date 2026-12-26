---
id: pid-lpu1
status: open
deps: []
links: []
created: 2026-12-26T16:23:13Z
type: bug
priority: 3
tags: [tests, tooling, flaky]
---
# A rebase can leave the built commit stale in an incremental core build

scripts/pr-checks.sh rust failed jsbuild::source::tests::manifest_names_the_shipped_commit after a rebase (2026-12-26, pid-iqld work): the embedded base manifest named the commit before the rebase, while runtime-js/dist/repo/commit named the new one. The same test passed when rebuilt and run alone. An interrupted build (session restart) preceded it, so the cause is not established: check core/pidroid-core/build.rs's rerun-if-changed for dist/repo and the git refs.

