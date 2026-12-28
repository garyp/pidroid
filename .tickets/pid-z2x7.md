---
id: pid-z2x7
status: open
deps: []
links: []
created: 2026-12-28T00:41:53Z
type: chore
priority: 3
tags: [core, runtime-js, tests, review, release-2-5]
---
# Tidy the waiting-message leftovers from the pid-97de review

Deferred minors from the review of pid-97de. (1) pendingSends reads the inbox on every feed push (runtime-js/src/composer-sends.ts). (2) A send while idle has no size cap, unlike a waiting one. (3) begin_send needs boot_lock (core/pidroid-core/src/ui/app.rs). (4) No test for discarding a conversation or crashing with messages waiting, nor for a kill between begin_send and admission.

