---
id: pid-5cd2
status: closed
deps: []
links: []
created: 2026-12-28T16:30:00Z
type: bug
priority: 2
tags: [core, release-2-5]
---
# Reserve the scheduled-failure extension name (registry test fails on main)

tool_views::registry_names_are_reserved_against_the_booted_registry fails: the booted registry has scheduled-failure (runtime-js/src/scheduled-failure.ts, added by #337) but builtin_extensions() / the reserved names in core/pidroid-core/src/ext/mod.rs do not list it, so an installed extension could take the name. Not in CI's quick tier. Found in pid-50fs's full integration run.

## Acceptance Criteria

The test passes and the name is refused to installed extensions.


## Notes

**2026-12-29T03:01:39Z**

Listed scheduled-failure in build-config.json otherExtensions, so it is in the reserved built-in names. registry_names_are_reserved_against_the_booted_registry failed without it and passes with it.
