---
id: pid-5dqn
status: open
deps: [pid-8j57]
links: [pid-i7k7]
created: 2026-11-29T00:00:00Z
type: feature
priority: 2
parent: pid-h374
tags: [phase-13]
---
# Agent roles

Named agents: a prompt plus a fixed set of tools and permissions (e.g. a read-only code reviewer, a scheduling agent with calendar access), used to start conversations or as sub-agents of the main agent.

- Owner's app notes (2026-11-29 / 2026-11-30): check prior art in other apps first.
- Overlaps sub-agents, so the owner had it designed together with them (v2 list, 2026-12-07); the draft is docs/superpowers/specs/2026-12-07-pidroid-v2-phase7-subagents-design.md (written under the pre-renumbering phase 7 name). Conversation profiles (Phase 11) are the permission ceilings roles would sit under; sub-agents only narrow them.

## Notes

**2026-12-24T15:24:03Z**

2026-12-24 (from pid-i7k7): pi-durable 1.11 discoveryCatalog() lets a subagent tool start a child with the APIs its task needs.
