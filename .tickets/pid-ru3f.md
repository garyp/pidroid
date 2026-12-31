---
id: pid-ru3f
status: closed
deps: []
links: []
created: 2026-12-31T15:57:04Z
type: chore
priority: 2
tags: [tooling, release-2-7]
---
# Format everything the format check checks with one command

2.6.0 retrospective (pid-fjb4). cargo fmt skips the frb_hidden modules (docs/agent-memory/rustfmt-hidden-modules.md). PRs 466 and 493 each carry several format-only commits, and format failures restarted check runs. Add a script that formats all the check covers.

## Acceptance Criteria

One command leaves scripts/pr-checks.sh rustfmt passing.


## Notes

**2026-12-31T16:39:15Z**

scripts/format.sh formats what the rustfmt and Dart format checks check; scripts/test.sh and scripts/pr-checks.sh check through it.
