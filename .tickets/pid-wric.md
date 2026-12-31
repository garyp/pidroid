---
id: pid-wric
status: closed
deps: []
links: []
created: 2026-12-31T15:57:04Z
type: chore
priority: 1
tags: [tooling, tests, owner, release-2-7]
---
# Stop repeating every PR check after a rebase or a small fix

2.6.0 retrospective (pid-fjb4). Full local checks were run again and again on one change: five pr-checks.sh runs, 134 minutes, between 17:47 and 20:21 on 12-30 before PR 471 merged (one of them after a rebase onto a Flutter badge change, one failing on a main broken by PR 474); four full runs, about 80 of 142 minutes, for the pid-fe05 fix (PR 498); three for PR 459. Proposed: implementers run focused tests only; one full run on the final commit; after a conflict-free rebase rerun only the jobs the incoming commits can affect, as scripts/release-retest.sh does for releases; format before starting a run; print a timestamp for each section so slow ones show (rust-affected was 10 minutes on PR 471). The owner's rule (AGENTS.md, Testing cadence, 2026-12-27) is that local checks pass on the final commit, so reusing results across a rebase needs the owner's answer. The first two parts do not.

## Acceptance Criteria

Testing cadence says when a run can be reused; a clean rebase onto an unrelated change does not rerun unaffected jobs.


## Notes

**2026-12-31T16:44:51Z**

Done: implementers run focused tests, format first, one full pr-checks.sh run on the final commit, start time and duration per job. AGENTS.md says a result holds for its commit only. Open: whether a run may be reused across a rebase (owner).

**2026-12-31T17:06:26Z**

Owner approved (2026-12-31): after a conflict-free rebase, scripts/pr-checks.sh --rebased <tested-commit> reruns only the jobs the incoming changes can affect.
