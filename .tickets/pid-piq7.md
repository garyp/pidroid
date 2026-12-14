---
id: pid-piq7
status: open
deps: [pid-xefg]
links: []
created: 2026-12-14T03:15:50Z
type: task
priority: 3
external-ref: gh-113
tags: [phase-7, core]
---
# Read the base manifest under BASE_LOCK; compare it with the APK's

proposal.rs, export_overlay.rs and install.rs read_base read the data-dir manifest without the lock; during a self-repair the worst case is a transient NotFound for one proposal or export, or an install refused with a Disk error (consuming the approval). Fix: a helper that retries under BASE_LOCK on NotFound. Also: the data-dir manifest is never compared with the APK's embedded one (final review triage).

