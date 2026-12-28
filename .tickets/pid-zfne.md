---
id: pid-zfne
status: open
deps: []
links: [pid-dkf3]
created: 2026-12-28T14:40:39Z
type: bug
priority: 4
tags: [core, runtime-js, review]
---
# Recreate a corrupt models.db

From the review of PR 351 (pid-dkf3). db/models.db is a cache of the providers' fetched model lists (runtime-js/src/models-store.ts). When the file is damaged, every read and write fails and is logged, so the lists are fetched at each start but never kept, until the user clears storage. Nothing in the SQLite facade lets the runtime delete a database; the core could move a damaged one aside at boot.

## Acceptance Criteria

A start with a damaged models.db stores and restores lists again.

