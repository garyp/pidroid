---
id: pid-fjb4
status: closed
deps: []
links: []
created: 2026-12-31T15:51:27Z
type: chore
priority: 2
tags: [docs, tooling]
---
# Run the 2.6.0 retrospective

The retrospective the project instructions require after each release: review each thread of 2.6.0 work (2.5.0 release, 2026-12-29, to 2.6.0, 2026-12-31) for changes that would improve quality or make work faster to build, test and merge, and ticket them for the product manager to rank. The owner raised: how long large tasks took, git scaling above all; large changes drifting into over-engineering or shortcuts; superpowers skills not actually being used.

## Acceptance Criteria

Findings cite evidence; improvements are ticketed


## Notes

**2026-12-31T15:57:05Z**

Findings (sampled transcripts, not read whole). Git scaling estimates confirmed: PR 448 built to merged 7h16, of which 1h48 went to the 2.5.0 race fix first; very long histories 4h43 to build (two whole-Linux clones of 54 and 61 minutes) and 4h50 to merge, about 134 minutes of it five pr-checks runs. Merging smaller changes with review during coding is not supported by the evidence: design answers took minutes, median PR open to merge was 24 minutes over the 23 PRs sampled in the review and UI threads, work was already split, and every extra PR repeats checks, rebase and approval. The update test running twice added no wall time: the first filled idle time. Larger waits outside our control of code: 2.5.0 release freeze (13h for one PR), cross-thread ordering (4.4h, own-code after PR 437). Not assessed: whether pid-a3mv and pid-2pdz helped. pid-w425 partly helped; pid-hyyl and pid-f47l helped. Tickets filed: pid-wric pid-rzuk pid-6izk pid-ru3f pid-hl59 pid-kisq pid-4r18 pid-acw4 pid-4h2v 
