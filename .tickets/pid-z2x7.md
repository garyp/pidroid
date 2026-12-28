---
id: pid-z2x7
status: closed
deps: []
links: []
created: 2026-12-28T00:41:53Z
type: chore
priority: 3
tags: [core, runtime-js, tests, review, release-2-5]
---
# Tidy the waiting-message leftovers from the pid-97de review

Deferred minors from the review of pid-97de. (1) pendingSends reads the inbox on every feed push (runtime-js/src/composer-sends.ts). (2) A send while idle has no size cap, unlike a waiting one. (3) begin_send needs boot_lock (core/pidroid-core/src/ui/app.rs). (4) No test for discarding a conversation or crashing with messages waiting, nor for a kill between begin_send and admission.


## Notes

**2026-12-28T01:12:55Z**

2026-12-28 (architect, PR 328): also bound composer.pending.<conversation> in Rust (count and bytes); each entry can hold 256 KiB, and a send that never ends leaves the list growing.

**2026-12-28T09:11:14Z**

begin_send takes boot_lock and needs it (it can open the policy store with no agent): no change. Bounds are in begin_send (1 MiB a message, 21 unadmitted sends and 4 MiB of text per conversation).

**2026-12-28T11:27:55Z**

begin_send already takes boot_lock and needs it; no change.
