---
id: pid-tg2e
status: closed
deps: [pid-2jly]
links: []
created: 2026-12-27T01:50:30Z
type: epic
priority: 1
tags: [release-2-4]
---
# Extensions own their permissions, and new abilities (2.4.0)

The release after 2.3.0. Owner (2026-12-27): "For 2.4.0 plan some work that is meaningful (not only bug fixes and leftover follow-ups) but doesn't need my input upfront. The rest can be bumped to 2.5.0." This replaces the earlier plan for this release; the work that starts with an owner brainstorm (pid-8far, the trusted-side design pid-32cv, pid-jlvo, pid-97de) is in the 2.5.0 epic.

Lanes, which can run in parallel. Tickets carry the tag release-2-4.
- Extensions own their permissions (owner direction, 2026-12-27; owner decision 35): remove the Rust push check, then pid-jcr9, pid-nwc3, pid-ntoq, in that order. pid-a2ta (the survey of built-ins, Rust side included) runs beside it with the architect, and pid-r9bs is a small fix in the same tool.
- Past conversations: pid-n7fh (owner observation).
- Skills from a git URL: pid-vl6x (owner observation).
- Questions and the Inbox: pid-qyw0 (agent questions), then pid-dzvp and pid-liy3.
- Own code: pid-4dxw.
- Dependencies: pid-4ny3 and the recheck of pid-jgtp, when PR 276's tickets are on main.

Rules for every lane: a new ability is built as a standalone extension on the public extension APIs where it can be (owner decision 35); where it would need a special permission in Rust, agree it with the permissions lane first. Open questions are decided by the lane, recorded, and shown to the owner at the end (AGENTS.md, Autonomy between phases). Pre-merge testing stays lean (AGENTS.md, Testing cadence). The gate for the release is the permissions lane up to pid-nwc3, with its migration from 2.3.0.

## Acceptance Criteria

The gate tickets are done, the other lanes' tickets are done or moved out with a note, and the release checklist passes.
