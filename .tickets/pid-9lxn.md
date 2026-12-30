---
id: pid-9lxn
status: open
deps: []
links: [pid-1l8y]
created: 2026-12-30T16:28:35Z
type: feature
priority: 2
parent: pid-4lgq
tags: [release-2-7, core, ui, limits]
---
# When a package build may not fit in memory, say the risk and let the user try

Today a build of an extension with packages is refused before it starts when the estimate (bundle_memory_need in core/pidroid-core/src/convert.rs) is over the free memory, and the card says so. Owner decision 36 (trust the user): instead, tell the user the risk and both numbers and let them try anyway, provided a build that runs out is stopped without harming the app. The architect confirms that condition first: the converter's limit on its own data is the free memory, but Android's low-memory killer still took other apps' cached processes in some over-limit runs, and killed PiDroid's runtime when no foreground service ran (docs/superpowers/spikes/2026-12-29-bundle-memory.md). Source: product manager's review of PR 466, 2026-12-30.

## Acceptance Criteria

A build estimated over free memory can be started from the card after the risk is stated; one that runs out leaves PiDroid running and says so.

