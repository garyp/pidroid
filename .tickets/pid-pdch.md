---
id: pid-pdch
status: in_progress
deps: []
links: [pid-y6nd]
created: 2026-12-22T02:11:15Z
type: chore
priority: 3
tags: [tests, core, tooling]
---
# Merge pidroid-core's integration tests into one test binary

pidroid-core has 126 integration test files under core/pidroid-core/tests/, each built and linked into its own executable (about 100-300 MB unstripped). One binary with a module per file (tests/all/main.rs or similar) links once: faster builds locally and in CI, a smaller target dir and cache. core/.config/nextest.toml's overrides select tests by binary(=name); they would select by test path (test(=module::name)) instead, and scripts/test.sh's remote pass names --test targets. Owner asked for this ticket (2026-12-22).

## Acceptance Criteria

pidroid-core's integration tests build into one (or a few) binaries; nextest overrides and test.sh passes select the same tests as before; the workspace pass passes.

