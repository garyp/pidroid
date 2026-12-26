---
id: pid-cgf3
status: in_progress
deps: []
links: []
created: 2026-12-26T14:40:49Z
type: chore
priority: 2
tags: [docs, tooling]
---
# Make the release checklist's publish step match what a cloud session can do

docs/release/checklist.md says the agent may publish the draft with gh api -X PATCH. A cloud session is refused ("releases is not permitted for this session type"), so only the owner can publish; 2.2.0 found this at the last step. Say that the owner taps Publish release. Also record the order 2.2.0 used: the owner tries the signed draft on the phone (export a backup, install over the last release, send a message) and publishes only after the released commit's tests pass, so both owner steps can be asked for in one message. Check whether the checklist's delete of an older draft is refused too. Add the refusal to docs/agent-memory/github-access.md.

## Acceptance Criteria

The checklist and the memory note say who publishes and what the owner does, with no step a cloud session cannot run left to the agent.

