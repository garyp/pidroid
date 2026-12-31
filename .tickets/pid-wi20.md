---
id: pid-wi20
status: open
deps: []
links: [pid-vdfw]
created: 2026-12-31T06:20:27Z
type: chore
priority: 3
parent: pid-8far
tags: [core, review, release-2-7]
---
# Fix the npm resolver's review minors

Minor findings from the review of the on-phone resolver (pid-vdfw).
- Denying the look-up refuses the proposal even when only an optional package is missing and a lock without it is ready (core/pidroid-core/src/ext/lookup.rs, look_up: `without` is used only when npm is unreachable).
- A range refused for over-long prerelease or build text (MAX_PRERELEASE) says it is "not an npm range" (ext/lookup.rs, check_written).
- The look-up card, capped at 20 listed packages, can still reach about 9 KB, from long names and ranges (ext/lookup.rs, note).
- core/pidroid-core/src/jsbuild/packages/summary.rs imports shared_packages from ext::bundle, so the packages module depends on the extension module.

