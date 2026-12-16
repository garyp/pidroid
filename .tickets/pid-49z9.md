---
id: pid-49z9
status: open
deps: []
links: []
created: 2026-12-16T17:46:16Z
type: chore
priority: 3
parent: pid-qhj6
tags: [git-source, review, tests]
---
# Git source editing: small follow-ups from the final review

Deferred minors from the final whole-branch review of the git source-editing work (.superpowers ledger, 2026-12-16):
- After the git built-in's addKeepingSymlinks, the restored index entries have zeroed stats, so those few files are re-hashed on every status (time only; results correct). runtime-js/src/builtins/git/fs.ts.
- isomorphic-git updateIndex without an oid, and stash, still restage a symlink path as 100644. The documented flow avoids both; fix or document if the agent hits it.
- Add device journey steps the review recommended: a statusMatrix (or status) over the seeded working copy at /files/repos/pidroid, and an offline rebase after an update (branch at the local pidroid-base-<12hex> tag, cherryPick).
- pack-repo.mjs locale (LC_ALL=C) and safe.directory handling is untested under another uid or locale.
- A gitignored file under runtime-js/src goes into the base but not the shipped commit (none today).

