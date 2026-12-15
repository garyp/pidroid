---
id: pid-ksub
status: closed
deps: []
links: []
created: 2026-12-15T00:29:08Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Workspace pass: load-sensitive failures under full parallelism on a 24-core host

In one full scripts/test.sh workspace pass (24 cores, 2400 tests, 1421 s) env_conformance (oversize_write_refused, flush_dir_on_directory_and_file, durable_env_conformance*, lease_covers_a_large_write, binary_reader_reads_past_the_per_call_cap), mcp_conformance pi_mcp_json_and_sse_over_egress, storage_conformance storage_policy_db_is_locked and attachments many_large_images_keep_working failed with RuntimeRestarted and similar; every one passed when run alone (15 s total). Looks like sandbox runtime children dying under load; the set differed between two runs. Found 2026-12-15 for pid-3kox. Check nextest test-threads and the CPU budgets in core/.config/nextest.toml (docs/agent-memory/test-timing.md).


## Notes

**2026-12-15T02:39:41Z**

2026-12-15: not reproduced by 12 stress iterations of the env_conformance binary at -j96 (all passed, 153 s). The failure was in the full 2400-test workspace pass, where tests that take about 1 s alone took 20 to 25 s. RuntimeRestarted is what a call gets when another call in flight hit a limit and restarted the runtime (agent.rs with_runtime), so the first error is hidden. Next: rerun the full pass with the first limit error logged.

**2026-12-15T03:47:09Z**

2026-12-15: root cause found in the full pass after narrowing the timing group: 'loading the conformance bundle: runtime CPU budget exceeded' (storage_conformance, env_conformance). The conformance bundle's evaluation takes about as much CPU as the default 2 s untrusted slice, so a loaded host pushes it over; the runtime restarts and calls in flight get RuntimeRestarted. Fix: CONFORMANCE_CPU_SLICE (20 s) for runtimes that load the bundle (conformance.rs, env/mcp/codemode conformance tests).
