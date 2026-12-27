---
id: pid-qyw0
status: closed
deps: []
links: []
created: 2026-12-03T23:10:01Z
type: feature
priority: 2
tags: [core, ui, release-2-4]
---
# Agent questions

A tool for the agent to ask the user something (choices, yes/no, text), parked on a Durable signal and shown in the Inbox like approvals.

- The architecture spec promises "agent questions" in the Inbox (L484, docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md), but nothing implements them.
- Source: the survey of unmerged v1 branches (2026-12-03): v1 `claude/a2ui-agent-docs-nwxzq`, the 2026-06-20 upstream-UI-compat spec, Part D.

## Notes

**2026-12-27T05:28:32Z**

Emulator check done (debug APK, run.cloud): choices and free text answered in the conversation, answered from the Inbox after a restart, dismissed by Back, notification from a scheduled run opens the conversation, Stop ends the run. Two bugs found there and fixed: the surface used `call` for `@call`, and a required check showed an error on a new question.
