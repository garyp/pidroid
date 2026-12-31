---
id: pid-yt4u
status: in_progress
deps: []
links: []
created: 2026-12-31T01:10:42Z
type: chore
priority: 1
---
# Make every agent use the superpowers skills

Owner (2026-12-31): every agent, subagents included, must use the actual superpowers skills. Thread sessions and their subagents get 'Unknown skill' for superpowers:*. The cloud environment's setup script installs superpowers@superpowers-marketplace, which takes precedence over the account's synced claude.ai copy; its skills are not in the session's skill list. Add the rule to AGENTS.md; change the environment with the owner's approval.

## Acceptance Criteria

A new thread and its subagent can invoke superpowers:systematic-debugging with the Skill tool.

