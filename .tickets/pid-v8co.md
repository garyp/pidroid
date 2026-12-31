---
id: pid-v8co
status: closed
deps: []
links: []
created: 2026-12-31T16:44:28Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, design, security, owner-observations, release-2-7]
---
# Plan the trusted side split and first slices (design steps 1 and 2)

Plan steps 1 and 2 of docs/superpowers/specs/2026-12-28-trusted-side-design.md (section 6) as pull requests that each leave main releasable. Product manager, 2026-12-31: ships in 2.7.0 only if finished when the release's small groups are, otherwise 2.8.0 (the owner agreed on 2026-12-31). The software architect reviews the plan before any building. Includes the tickets for the plan's tasks, and pid-alfp.

## Acceptance Criteria

A plan in docs/superpowers/plans reviewed by the software architect, with one ticket per task.


## Notes

**2026-12-31T16:53:19Z**

2026-12-31: the plan is docs/superpowers/plans/2026-12-31-trusted-side-split.md, with one ticket per task (pid-rgmu, pid-6lfw, pid-qzmw, pid-6uf2, pid-h224, pid-ion6 for step 1; pid-6bfk, pid-b0tj, pid-s3hr, pid-aubq, pid-alfp, pid-l1ni for step 2). It waits for the software architect's review; section 1 holds the decisions to check. This ticket closes when that review is done.

**2026-12-31T16:58:25Z**

2026-12-31: the software architect reviewed the plan: yes with changes, and yes on the new surface. The changes are in the plan and in pid-rgmu, pid-6lfw, pid-6uf2, pid-h224, pid-6bfk, pid-s3hr, pid-aubq and pid-alfp. The architect wrote the design, so AGENTS.md (Architecture) still asks for a fresh reviewer to check the plan against docs/architecture.md before this ticket closes.

**2026-12-31T17:02:40Z**

2026-12-31: a fresh reviewer checked the plan: ready with fixes. All findings held against the code and are in the plan and in pid-rgmu, pid-6lfw and pid-6uf2. One decision changed since the architect's review: an event that lost three tries runs alone (decision 5), because up to 100 cards may wait at once and sixteen overlapping tries would refuse calls. Broker::check gets an unavailable result, and the HopPin event is dropped.

**2026-12-31T17:03:32Z**

Plan written and reviewed by the software architect and a fresh reviewer; their findings are in it. One ticket per task.
