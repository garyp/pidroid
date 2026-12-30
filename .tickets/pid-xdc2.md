---
id: pid-xdc2
status: open
deps: []
links: []
created: 2026-12-30T15:13:02Z
type: bug
priority: 3
---
# Count SKILL.md as unshown when a new skill's diff cannot be stored

Review of PR 470: when a new skill's diff can't be stored (disk full) or compared, SKILL.md is not counted as unreadable, so a SKILL.md-only proposal offers a plain Add; if SKILL.md is also longer than the preview and the disk is still full, Show all errors and Add needs no second tap. core/pidroid-core/src/skills/diff.rs (compared with put_unshown_on_card, card_diff fallback). Needs a full disk and a long SKILL.md together.

