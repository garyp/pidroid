---
id: pid-rgmu
status: closed
deps: [pid-v8co]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core, tests]
---
# Trusted side split 1: interface crate, the seam and the recording harness, on spending

Task 1 of docs/superpowers/plans/2026-12-31-trusted-side-split.md. Adds the crates pidroid-trusted-iface (messages) and pidroid-trusted (the trusted side, in Rust), the commit of a reply with its revision and facts check, and the harness that records and replays exchanges, written against the first real messages: spending reached 80% or its limit, and setting the limits (design 4.8). First task of the split by the architect's ruling of 2026-12-29 (pid-sov5). Touches gateway.rs, which pid-ucax may too.

## Acceptance Criteria

The spending notices, audit rows and limits behave as before; the committed spending exchanges replay; a trusted statement can only read rows, or in a reply change rows (no transaction control, schema change, PRAGMA, ATTACH or VACUUM), in every build, on the store the agent opens (PolicyStore::in_data_dir); a crate test keeps pidroid-core out of both crates' dependencies.


## Notes

**2026-12-31T17:35:27Z**

Built: core/trusted-iface, core/trusted, pidroid-core/src/trusted (seam, recording), policy/statements.rs (authorizer), spending on it. The revision and facts counters are pid-6lfw's (plan Task 2).
