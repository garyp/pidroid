---
id: pid-alfp
status: open
deps: [pid-ln4k]
links: []
created: 2026-12-28T19:11:23Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, android, security, owner, owner-observations, release-2-6]
---
# Check on a phone before the trusted JavaScript ships: start time, memory, and background kills of a long-lived process

docs/superpowers/specs/2026-12-28-trusted-side-design.md, sections 6 (step 2) and 12: the code mode script process lives for one script, so it cannot show whether Android kills a long-lived confined process in the background, for example during a scheduled run with the screen off. If it is killed, every request waits for a cold start or is refused. Check this on a real phone before step 2 (the trusted JavaScript process) ships, aimed at 2.8.0; not needed now. Keep what the owner has to do small. If the owner tests a release on a phone before then anyway, the script process's start time there is a useful number at no extra cost, but nothing is asked of him for it.

## Acceptance Criteria

Recorded on a phone before step 2 ships: whether the process survives in the background with the screen off, and what the app does when it does not.


## Notes

**2026-12-28T20:40:00Z**

From pid-kmjn: also measure the trusted process's start time and memory on the phone, loaded as stripped bytecode, against the table in docs/superpowers/spikes/2026-12-28-trusted-process-cost.md.

**2026-12-28T20:41:15Z**

2026-12-28: outcome of the emulator measurement (pid-kmjn, docs/superpowers/spikes/2026-12-28-trusted-process-cost.md), with 1 MB of code: cold start 88 ms (limit 300), one event and reply 0.29 ms (limit 5), memory 22.6 MiB by PSS (limit 20). By the thresholds named beforehand, memory is over its limit and the start is over a quarter of its limit, so both call for a check on a phone. The architect's reading: neither puts the plan in doubt, and the split in 2.7.0 does not wait. So this ticket measures three things on a phone before step 2 ships (2.8.0): start time; memory (PSS) with a bundle of realistic size; and whether Android kills a long-lived process in the background. It also tries stripped bytecode, which is unmeasured and the obvious way to bring memory down. Still nothing is asked of the owner for it now.

**2026-12-29T12:39:02Z**

2026-12-29: moved to 2.6.0, before any slice moves (docs/superpowers/specs/2026-12-28-trusted-side-design.md step 0b). The owner runs a development build with the idle trusted process (pid-ln4k) for a day or two; it counts how often Android stopped the process and its memory. If the check fails, the plan changes before any policy has moved. This is the one thing the trusted-side work asks of the owner; ask him when the build is ready, not before.

**2026-12-29T17:45:04Z**

2026-12-29: the packages limits amendment (docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, last section, item 3) adds a phone check to this one: the converter's memory limit sized from the phone's free memory, measured on an emulator at about 48 bytes per input byte.

**2026-12-29T23:58:49Z**

2026-12-29: the trial build (2.5.0 plus only the idle trusted process, version 2.5.0-trial1, code 20501) is built, reviewed and checked on an emulator, on branch claude/trusted-trial-2.5.0 (bundle: project files pid-ln4k/trial.bundle). Waiting for the owner's yes to push it and run the release workflow on it, asked on a card in the pid-ln4k thread.

**2026-12-30T02:13:09Z**

2026-12-30: the npm loader plan's memory figures are not measured on a phone. One real package build (install an extension with an npm dependency) belongs in this phone visit, so the owner is asked once.
