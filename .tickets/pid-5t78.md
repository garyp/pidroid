---
id: pid-5t78
status: open
deps: []
links: [pid-3zgj]
created: 2026-12-29T23:29:12Z
type: chore
priority: 3
tags: [tests, core]
---
# Read base bytecode from the prefilled cache in core tests

Tests that call jsbuild::test_support::base_code() or base_bytecode() (tests/sandbox.rs, sandbox_process.rs, ext_tests.rs, lazy_chunks.rs, adversarial_exfil.rs, adversarial_spend.rs, agent_lifecycle.rs), or boot on a cache miss through BaseConverter, still build the base with Rolldown in every process, several seconds each. base_derived() already reads the prefilled entry (runtime-js/dist/base-cache); the entry also holds the entry and chunk bytecode. Found while measuring pid-3zgj.

## Acceptance Criteria

Those that need only the bytecode read it from the prefilled entry, with before and after times, and no coverage lost.

