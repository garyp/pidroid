---
id: pid-a55s
status: open
deps: [pid-btix, pid-h045]
links: []
created: 2026-12-28T10:34:21Z
type: task
priority: 3
tags: [core, runtime-js, release-2-6]
---
# Move skills into an ordinary extension

Once the reviewed-change primitive and extension settings pages exist, and user jobs are open to extensions, skills (finding, the prompt section, the skill tool, install from git, the Settings list, the composer pick) become a normal extension using only the official APIs (owner decision 35; owner, 2026-12-28). The same may serve prompt templates. Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 6.

## Acceptance Criteria

Skills run as an extension with no skill-specific code in the core, and an update keeps installed skills.

