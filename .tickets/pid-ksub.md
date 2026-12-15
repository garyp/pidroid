---
id: pid-ksub
status: open
deps: []
links: []
created: 2026-12-15T00:29:08Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Workspace pass: load-sensitive failures under full parallelism on a 24-core host

In one full scripts/test.sh workspace pass (24 cores, 2400 tests, 1421 s) env_conformance (oversize_write_refused, flush_dir_on_directory_and_file, durable_env_conformance*, lease_covers_a_large_write, binary_reader_reads_past_the_per_call_cap), mcp_conformance pi_mcp_json_and_sse_over_egress, storage_conformance storage_policy_db_is_locked and attachments many_large_images_keep_working failed with RuntimeRestarted and similar; every one passed when run alone (15 s total). Looks like sandbox runtime children dying under load; the set differed between two runs. Found 2026-12-15 for pid-3kox. Check nextest test-threads and the CPU budgets in core/.config/nextest.toml (docs/agent-memory/test-timing.md).

