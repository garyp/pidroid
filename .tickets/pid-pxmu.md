---
id: pid-pxmu
status: open
deps: []
links: []
created: 2026-12-30T07:22:34Z
type: task
priority: 3
tags: [core, ux]
---
# Package review: revisit the limits that leave skills out

The review carries previews only (core/pidroid-core/src/skills.rs, UiTextPreview) and pages the whole text, so MAX_PACKAGE_REVIEW_TEXT_BYTES (2 MiB, later items are 'Not shown') and the 256 KiB SKILL.md limit of core/pidroid-core/src/pi_package.rs no longer protect a message's size. Judge them against owner decision 40 (docs/superpowers/specs/2026-12-29-limits-from-the-environment.md); staged reviews are held in memory.

