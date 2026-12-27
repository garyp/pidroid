---
id: pid-tg2e
status: open
deps: [pid-2jly]
links: []
created: 2026-12-27T01:50:30Z
type: epic
priority: 1
tags: [release-2-4]
---
# Packages on the phone and the trusted-side design (2.4.0)

The release after 2.3.0. Owner decision (2026-12-27): asked whether to move the signed trusted side (pid-sov5) up, with pid-8far in the next release after 2.3.0 and the design started alongside it, the owner answered "Yes let's do that".

Scope:
- pid-8far, Phase 9: upgrading npm packages on the phone. Built in this release. It keeps its own phase epic; its children carry the tag release-2-4 as well as phase-9.
- The design of pid-sov5, Phase 10: the signed trusted side (the design ticket under that epic). Brainstorm and spec only, with the architect. The build of pid-sov5 is not scheduled.
- Other tickets added to this release carry the tag release-2-4. The rest of the scope is proposed in the product thread and recorded here once agreed.

Pre-merge testing stays lean (AGENTS.md, Testing cadence). Tag: release-2-4.

## Acceptance Criteria

pid-8far is released, the trusted-side design is written and reviewed by the architect and the owner, and the other agreed tickets are done or moved out with a note.

