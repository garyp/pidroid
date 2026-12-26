---
id: pid-xeuj
status: in_progress
deps: [pid-40lr]
links: []
created: 2026-12-25T13:58:14Z
type: task
priority: 2
parent: pid-2jly
tags: [core, runtime-js, conversation-and-approvals]
---
# Say when a proposal descends from the shipped commit but lacks the carried-over edits

After an update carries the user's edits over, they are on refs/pidroid/rebased/<new>, not on the user's branch. A source folder at the new version without them (e.g. an untouched main that follow just moved) takes a commit that descends from the shipped commit, so a proposal from it is accepted and installing it drops the carried-over edits. Say so in the source proposal's tool result or approval card. The guidance in own-code.md is the only guard today. Related code: core/pidroid-core/src/jsbuild/proposal.rs, src/jsbuild/follow.rs (is_current). Source: architecture review of PR #214.

## Acceptance Criteria

A proposal that descends from the shipped commit but not from the carried-over commits says so before the user approves it.

