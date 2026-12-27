---
id: pid-vl6x
status: in_progress
deps: []
links: [pid-82bs, pid-6w2b]
created: 2026-12-22T01:29:40Z
type: feature
priority: 2
tags: [core, ui, runtime-js, security, owner-observations, release-2-4]
---
# Install skills from a git URL and update them

Owner request (2026-12-19): add the ability to add skills via a git URL. It should clone the skill locally, and also provide a way to pull updates if the URL points at a branch, or to update the URL itself to a newer version if the URL points at a specific tag or SHA.

Today: a user skill is a directory under /files/skills/<name>, discovered by the skills built-in and usable only while the user has approved exactly its current files (hash) and left it on (core/pidroid-core/src/skills.rs; record in <config>/skills.json). Settings → Skills can import a .zip/.skill archive or a Pi package, review it (name, description, full SKILL.md, every file, scripts note), turn it on and delete it (ui/lib/settings/skills_page.dart, skill_review_page.dart). Nothing records where a skill came from or how to update it, and there is no git-based install.

Wanted:
- Add a skill from a git URL. The user gives the URL (and a ref: branch, tag or SHA, and maybe a subdirectory for monorepos); PiDroid clones just the skill, runs the existing review (every file, scripts note), and only on approval places it under /files/skills and records its source.
- Branch sources: an Update action checks the remote branch, shows what changed (the new files or a diff), and applies only after review and approval; an unchanged branch reports up to date.
- Tag/SHA sources: no moving update; offer changing the URL/ref to a newer one, then review as above.
- The recorded source (URL, ref and resolved commit) is shown in Settings with the skill; on/off, invocation and offline use stay as they are.
- Failures (network error, not a skill, changed while reviewing) leave the installed skill untouched, and the exact-hash review rule is never bypassed.

Open questions: which component does the clone (Settings is trusted UI while the git implementation lives in the runtime's git tool), how subdirectories and monorepos are named, caps on files and size, whether an automatic update is ever acceptable, and how credentials for private repositories are supplied.

Pointers: core/pidroid-core/src/skills.rs (review/import/approve and the record), ui/lib/settings/skills_page.dart and skill_review_page.dart, and the runtime git built-in (runtime-js/src/builtins/git) for the clone/fetch mechanics.

Acceptance: a skill can be added from a git URL after reviewing its contents; a branch URL can be checked and updated after reviewing the diff; a tag/SHA URL can be repointed and reviewed; the source is shown in Settings; an update never bypasses review; an installed skill works offline.

## Notes

**2026-12-27T04:24:43Z**

Built on branch claude/project-thread-hcvy0x; checked on an emulator against the mock git server and github.com; Product manager accepted. Left out on purpose: multi-select of skills, install from chat, private repositories on hosts other than github.com, automatic updates. Follow-ups: pid-82bs (needs a model provider), pid-6w2b (heap).
