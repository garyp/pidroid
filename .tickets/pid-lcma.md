---
id: pid-lcma
status: open
deps: []
links: [pid-oe8z]
created: 2026-12-31T16:55:52Z
type: task
priority: 2
tags: [core, security, release-2-8]
---
# Move the skill fetch and extension user jobs onto the reserved job root

User-job folders belong under one reserved root (/workspace/.jobs, broker/job.rs) where only a job's own lease reaches its own folder and no grant or other lease reaches anything. Create pull request uses it from the start. Move the skill fetch (FETCH_DIR = /workspace/.skill-fetch, agent/skill_fetch.rs, and its start-up sweep in agent.rs) and pid-oe8z's job folders onto it. Source: software architect on the pull request design; docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md section 5.4.

## Acceptance Criteria

The skill fetch and extension user jobs use folders under the reserved root; a conversation with a grant on /workspace cannot reach them.

