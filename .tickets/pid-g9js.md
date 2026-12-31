---
id: pid-g9js
status: open
deps: [pid-1l8y, pid-vdfw]
links: []
created: 2026-12-28T12:56:21Z
type: feature
priority: 2
parent: pid-8far
tags: [core, ui, docs, release-2-6]
---
# Show the assistant and Settings which packages are on the phone

A read-only tool listing stored packages, the agent docs on declaring dependencies, and the space each extension's packages take in Settings. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 4.1 and 5.1.

## Acceptance Criteria

Offline, the assistant writes an extension from stored packages only, and Settings shows the space.


## Notes

**2026-12-28T12:58:16Z**

Also: deleting an extension frees the packages nothing else uses, and packages stay while any kept extension or PiDroid version names them (design section 4.1, requirement 10).

**2026-12-31T00:58:16Z**

pid-bqtr re-review (2026-12-31): tagged release-2-6 but pid-4lxn does not depend on it, so 2.6.0 can ship without removing downloaded packages. Either split the sweep into 2.6.0 or add it to known-limits.
