---
id: pid-eelw
status: open
deps: []
links: []
created: 2026-12-24T01:35:21Z
type: task
priority: 3
---
# Selective restore: deferred review minors

From the final review of pid-zjx0: (1) a full restore also needs a readable device policy.db, which matters for pidroid-cli restore on a damaged data dir; (2) sync_tree follows symlinks, so a dangling link inside the kept skills fails the restore; (3) checking the backup again re-ticks every part; (4) no test for a corrupt device config/skills.json with a part unticked, or for Keys as the only ticked part.

