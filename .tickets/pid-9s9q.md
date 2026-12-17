---
id: pid-9s9q
status: open
deps: []
links: []
created: 2026-12-16T16:34:27Z
type: chore
priority: 4
parent: pid-qhj6
tags: [git-source, core]
---
# Store the source update notice kind as SourceUpdate at the next policy.db schema bump

NoticeKind::SourceUpdate is still stored as the string "SourceEditsParked" in policy.db (core/pidroid-core/src/policy/mod.rs). Renaming the stored string bumps policy.db's schema to 11 and needs the datadir-2.0.0 fixture re-captured (format_versions_pinned, release_fixture_opens). Do it with the next policy.db bump; no migration (pre-release policy). Source: final review M7, git source editing.

