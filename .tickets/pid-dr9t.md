---
id: pid-dr9t
status: open
deps: []
links: []
created: 2026-12-30T01:40:29Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, core]
---
# Let a code-mode script write a file over 1 MiB

A script's tools.write of more than 1 MiB is refused with 'RangeError: the script sent the host too much'. One tool call's arguments are capped by MAX_CODEMODE_MESSAGE_BYTES (1 MiB; also 16 MiB for all calls of a run, MAX_CODEMODE_CALL_BYTES_PER_RUN) in core/codemode/src/wire.rs; the message comes from core/codemode/src/vm.rs. The cap protects the app process's memory (plan 2c); its number has no measurement. Audit: docs/superpowers/references/2026-12-29-limits-audit.md (verdict REBASE: raise to the runtime boundary cap).

## Acceptance Criteria

A script writes a file over 1 MiB, or the limit is measured and named in the limits audit.

