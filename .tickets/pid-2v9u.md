---
id: pid-2v9u
status: open
deps: []
links: []
created: 2026-12-29T17:12:02Z
type: chore
priority: 3
tags: [tests, core, review]
---
# Capture more of the stored states in the release data-dir fixture

capture_release_fixture (core/pidroid-core/tests/backup.rs), run by scripts/capture-datadir-fixture.sh after each release, fills only the states that 2.2.0 had. The 2.5.0 fixture therefore has an empty db/models.db (the mock serves no model list) and no permission on an extension's own path, waiting card or unused Once answer as that release writes them, so a later migration of those is not tested against release data. Check which stored states each release adds and have the capture write them; a released fixture is never re-captured, so this helps from the next release on. Source: review of the PR adding the 2.5.0 fixture.

## Acceptance Criteria

The capture writes a cached model list and the permission and card states the current formats hold, before the next release is captured.


## Notes

**2026-12-31**

The 2.6.0 fixture has the same gap for what 2.6.0 adds: no archived conversation, answered question, card note or extension with downloaded npm packages (review of the PR adding it). Extend the capture before 2.7.0 is captured.
