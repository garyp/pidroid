---
id: pid-7l5s
status: closed
deps: []
links: []
created: 2026-12-29T13:53:42Z
type: bug
priority: 1
parent: pid-4lgq
tags: [limits, owner-observations, android, ui, release-2-6]
---
# Stop attachments being dropped silently and lift their caps

The Files picker takes only the first 8 picks, and a file that fails to stage is only logged when another succeeds (ui/android/app/src/main/java/app/pidroid/Attachments.kt, stageAll). Then re-base the 8-file and 64 MiB caps on free storage and memory, checking the readers downstream. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Every picked file is attached or the user is told which was not and why.


## Notes

**2026-12-29T14:31:08Z**

Done as planned (docs/superpowers/plans/2026-12-29-pid-7l5s.md): no count bound, no progress bar beyond 'Adding files…'. Staging allocates the reported size plus the 8 MiB reserve and truncates to the size, so that caches Android clears leave the reserve free. Image notice: pid-qtn6. Not yet checked on a device: pick 12 files and one over 64 MiB in the Files picker.
