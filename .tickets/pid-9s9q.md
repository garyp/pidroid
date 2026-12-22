---
id: pid-9s9q
status: closed
deps: []
links: [pid-t28a]
created: 2026-12-16T16:34:27Z
type: chore
priority: 4
parent: pid-qhj6
tags: [git-source, core]
---
# Store the source update notice kind as SourceUpdate at the next policy.db schema bump

NoticeKind::SourceUpdate is still stored as the string "SourceEditsParked" in policy.db (core/pidroid-core/src/policy/mod.rs). Renaming the stored string bumps policy.db's schema to 11 and needs the datadir-2.0.0 fixture re-captured (format_versions_pinned, release_fixture_opens). Do it with the next policy.db bump; no migration (pre-release policy). Source: final review M7, git source editing.


## Notes

**2026-12-19T02:09:10Z**

Done in the commit 'Store the source update notice kind as SourceUpdate (policy.db schema 13)' on claude/happy-fermi-ksbejv (Phase 8 final review fix wave): as_str() returns "SourceUpdate", policy.db schema 12 -> 13 with no migration, and the datadir-2.0.0 fixture recaptured.

**2026-12-22T08:12:14Z**

2026-12-22: the rename shipped after 2.0.0 without a migration; PR #155 adds the migration from 2.0.0's policy.db (schema 10, stored 'SourceEditsParked') and tests it on the datadir-2.0.0 fixture re-captured from the v2.0.0 tag.
