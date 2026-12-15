---
id: pid-c59s
status: closed
deps: [pid-ba05]
links: []
created: 2026-12-14T12:32:25Z
type: epic
priority: 1
tags: [phase-7c]
---
# Phase 7c: Tickets tools in the app

A generic tickets extension: a TypeScript library for wedow/ticket's format and rules, and deferred ticket_list, ticket_show and ticket_write tools covering tk's commands, so the agent in the app needn't edit ticket files by hand (owner priority, 2026-12-14). Pure JS in the extension, so the on-device agent can build it through own-code editing. Design: docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md, 'Phase 7c'.


## Notes

**2026-12-15T09:16:05Z**

Done in PR garyp/pidroid#127 (branch claude/fervent-cannon-lvas0s).
