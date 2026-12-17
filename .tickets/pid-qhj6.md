---
id: pid-qhj6
status: closed
deps: [pid-ba05]
links: []
created: 2026-12-14T12:25:20Z
type: epic
priority: 2
tags: [git-source, runtime-js, core]
---
# Edit PiDroid's own JS through git

PiDroid's JS becomes an ordinary git working copy on the phone, shipped in the APK as a one-commit repository of the
whole monorepo at the build commit, so self-modification works offline from the first start. The agent edits and
commits; the user approves a commit; Rust (gix) reads it, builds, smoke-tests and installs it as today. After an APK
update Rust rebases the installed commits onto the new base at boot (cherry-pick per commit); only conflicts need the
agent. Pushing and pull requests become optional git steps. Replaces the drafts, the per-file parking and the Git Data
API upload of Phase 7.

Owner (2026-12-16): "Just trying to simplify where possible and reuse basic building blocks instead of building lots
of custom functionality." Self-modification must work fully offline; pushing upstream and tickets are optional
(owner decision 34).

Tag: `git-source` (this epic and its children). Design: docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md
(design ticket under this epic). Earlier idea: docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md,
'Editing PiDroid's own code'.

## Notes

**2026-12-16T15:29:17Z**

PR to follow from branch claude/git-source-editing-1797407902

**2026-12-16T20:35:12Z**

Done in garyp/pidroid PR #143 (branch claude/git-source-editing-17974428387072). Follow-ups: pid-0g9e, pid-nbhj, pid-a5ak, pid-au2b, pid-9s9q, pid-49z9.
