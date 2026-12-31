---
id: pid-aubq
status: open
deps: [pid-s3hr, pid-94ud]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core, runtime-js, android, docs]
---
# Trusted process 4: switch permissions to JavaScript and delete their Rust

Task 10 of docs/superpowers/plans/2026-12-31-trusted-side-split.md. The app decides permissions in the trusted process, every build starts it, the moved Rust is deleted, and docs/architecture.md and owner decision 38 say that the trusted JavaScript is trusted (design appendix A). Waits for pid-94ud, which changes the start of the agent in agent.rs.

The test that gives the Rust and JavaScript validate_spec the same cases has a comment citing the plan's section, until pid-hubs removes the Rust copy.

## Acceptance Criteria

No Rust copy of a moved decision is left; the whole test suite passes with the JavaScript deciding; memory and start time are measured on the emulator and written in the design.

