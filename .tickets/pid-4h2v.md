---
id: pid-4h2v
status: closed
deps: []
links: []
created: 2026-12-31T15:57:05Z
type: chore
priority: 2
tags: [tooling, owner, release-2-7]
---
# Stop auto mode from holding up authorised merges

2.6.0 retrospective (pid-fjb4). Auto mode refused a merge the thread was authorised to make on PRs 398 (about 42 minutes, 12-29), 437 and 472 (12-30). 398 and 437 waited for messages from the owner; on 472 the coordinator passed on approvals already given and it merged about 40 seconds after the block was reported. Ask the owner whether to add a permission rule for the merge command.

## Acceptance Criteria

The owner has answered.


## Notes

**2026-12-31T17:07:14Z**

Owner answered yes (2026-12-31), limited to merges a thread is already allowed to make. Claude Code docs (settings.md 'Settings in cloud sessions', claude-projects.md) say project cloud threads apply no .claude/settings.json permission rules and no user settings from the owner's machine, and project settings have no such rule, so there is nothing to set. The approval is written into AGENTS.md (Testing cadence), which auto mode reads; it may still not count it, and then the thread asks the coordinator, which passes on the approval.
