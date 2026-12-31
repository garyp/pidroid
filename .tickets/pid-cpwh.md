---
id: pid-cpwh
status: open
deps: []
links: []
created: 2026-12-31T00:58:16Z
type: bug
priority: 2
tags: [core, ui, security, review, release-2-7]
---
# Settings skill review: show the diff of every file before Turn on

Found by the re-review of the slow 2.6.0 work (pid-bqtr, 2026-12-31), by reading the code.

core/pidroid-core/src/skills.rs review, import_skill and review_fetched (when nothing is replaced) set diff: None, so ui/lib/settings/skill_review_page.dart shows SKILL.md and only the names of other files, with a plain Turn on. An archive that replaces an installed skill shows no diff either. Older than 2.6.0; the paged diff from #447 is wired only to fetched updates. pid-1m5w replaces this screen for the user's own adds.

