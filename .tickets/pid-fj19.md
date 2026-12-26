---
id: pid-fj19
status: open
deps: []
links: [pid-m6u3, pid-78vj]
created: 2026-12-24T17:49:10Z
type: chore
priority: 3
tags: [core, review, daily-reliability]
---
# Close small gaps left by durable proposals

Minor findings from the review of pid-m6u3 (core/pidroid-core):
- A proposed skill add keeps the diff it was made with, so it can be stale after a restart.
- A crash inside skills' replace_at, or a failed skill write on accept, consumes the proposal.
- A git IO error while reading a stored source proposal back drops it instead of retrying.
- A candidate sandbox timeout is not treated as retryable.
- One unreadable stored skill row fails the whole load.
- The notice for a delayed build is titled 'A code change was not installed'.
- The Inbox badge does not count source cards (see pid-78vj). Resolved by pid-78vj: the badge counts every proposal.


## Notes

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.
