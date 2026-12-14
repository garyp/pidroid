---
id: pid-bwdj
status: open
deps: []
links: []
created: 2026-12-14T11:14:53Z
type: chore
priority: 3
external-ref: gh-114
tags: [tooling, tests]
---
# Add a check for the skills, memory index and ticket deps

From the tickets-branch review (PR gh-114): nothing checks that every .agents/skills/<name> has its .claude/skills/<name> symlink, that every docs/agent-memory/*.md file is in MEMORY.md and every index link resolves, that scripts/tk dep cycle is clean, or that no open phase child is ready while its epic is blocked. A short read-only script, run from scripts/test.sh.

