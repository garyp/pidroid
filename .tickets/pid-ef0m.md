---
id: pid-ef0m
status: open
deps: []
links: []
created: 2026-12-24T17:51:32Z
type: chore
priority: 3
tags: [core, review, daily-reliability]
---
# Move the source proposal retry driver from agent.rs into jsbuild

Architecture review of PR 188 (2026-12-24): install_when_approved in core/pidroid-core/src/agent.rs grew the retry and give-up logic for recovered proposals (PROPOSAL_RETRY, PROPOSAL_TRIES, notice_proposal). It belongs in core/pidroid-core/src/jsbuild beside proposal_recovery.rs, leaving agent.rs the wiring.


## Notes

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.
