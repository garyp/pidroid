---
id: pid-hubs
status: open
deps: [pid-aubq]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, owner-observations, core, runtime-js]
---
# Trusted slice: permission sentences and Inbox words, in Settings and at restore

Step 3 of docs/superpowers/specs/2026-12-28-trusted-side-design.md; section 'Carried findings' of docs/superpowers/plans/2026-12-31-trusted-side-split.md. grant_sentence, grant_status and the Inbox texts (ui/inbox.rs) move to the trusted side. Carries paper review finding 13: the restore screen words a backup's permissions in a process where the core never starts, from a staged copy of the store, so the trusted process must be startable from there and the read service must name its store. Until then the words stay in Rust for Settings and restore alike, so there is one copy.

## Acceptance Criteria

The restore screen and Settings show the same sentences as before; a restore works with the core never started.

