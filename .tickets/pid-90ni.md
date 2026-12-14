---
id: pid-90ni
status: open
deps: [pid-xefg]
links: []
created: 2026-12-13T09:01:04Z
type: chore
priority: 2
tags: [tests, flaky]
---
# Flaky egress abort tests

fetch_abort_cancels_card_unless_closing failed under load in the Phase 7 phase-end run (now runs with every CPU, core/.config/nextest.toml); abort_before_headers_cancels passed only on retry. The final review saw nothing pointing to a lost cancel, but the num-cpus change could hide one: make the timeout message record whether pending was non-empty and whether waiting_tasks was empty, and run it 100 times under stress.

