---
id: pid-alfp
status: open
deps: []
links: []
created: 2026-12-28T19:11:23Z
type: task
priority: 3
parent: pid-sov5
tags: [phase-10, android, security, owner]
---
# Check on a phone that Android does not kill a long-lived policy process in the background

docs/superpowers/specs/2026-12-28-trusted-side-design.md, sections 6 (step 2) and 12: the code mode script process lives for one script, so it cannot show whether Android kills a long-lived confined process in the background, for example during a scheduled run with the screen off. If it is killed, every request waits for a cold start or is refused. Check this on a real phone before step 2 (the trusted JavaScript process) ships, aimed at 2.8.0; not needed now. Keep what the owner has to do small. If the owner tests a release on a phone before then anyway, the script process's start time there is a useful number at no extra cost, but nothing is asked of him for it.

## Acceptance Criteria

Recorded on a phone before step 2 ships: whether the process survives in the background with the screen off, and what the app does when it does not.


## Notes

**2026-12-28T20:40:00Z**

From pid-kmjn: also measure the trusted process's start time and memory on the phone, loaded as stripped bytecode, against the table in docs/superpowers/spikes/2026-12-28-trusted-process-cost.md.
