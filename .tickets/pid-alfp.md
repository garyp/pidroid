---
id: pid-alfp
status: open
deps: [pid-aubq]
links: []
created: 2026-12-28T19:11:23Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, android, security, owner, owner-observations, release-2-7]
---
# Test the trusted JavaScript process by stopping it, and on the owner's phone when he tries the 2.7.0 draft

docs/superpowers/specs/2026-12-28-trusted-side-design.md, section 6, steps 0b and 2. There is no trial build and no separate phone visit: the trial build (2.5.0-trial1) and the branch claude/trusted-trial-2.5.0 are dropped. The owner's point of 2026-12-30, as the coordinator relayed it: how often Android stops the trusted process does not matter, since the code must handle a stop anyway. Earlier notes below that speak of a trial build or of waiting for the owner's yes are history.

What replaces it, in 2.7.0 (step 2):

1. Emulator tests stop the process on purpose: kill and freeze it while idle, during an event, after a reply's commit and before its effects, while an approval, a question or a review waits, and while a call ends. Time to restart is measured.
2. Once the process does real work, every build counts its stops and restart times in Diagnostics and the bug report. Until then they stay out of sight.
3. The owner tries the 2.7.0 draft on his phone before it is published ("Ask the owner to try the draft" in docs/release/checklist.md, section 3: arm64 cannot run on run.cloud, and a phone maker's Android may treat the process differently). The script, about two minutes: open the app; send one message; answer one approval; force-stop the app in Android's settings and open it again; send a message and answer one more approval; open Diagnostics and read the trusted process's start time and stop count. Say that this release needs it in the release-notes message to the owner, as the checklist has it.

The converter's memory on a real phone (packages design, limits amendment, item 3) has no visit to ride on: each build's figures go into Diagnostics and the bug report in 2.6.0, and the owner's first real install gives the reading.

## Acceptance Criteria

- Emulator: for each stop point above, nothing is lost, nothing is done twice, and no request is answered as the user's denial. A waiting card is still there after the restart and an answer already given takes effect exactly once. A stop in the middle of a turn ends as a stop of the agent process does today.
- The restart time is measured and written in the design. Over about a second on the emulator, the chat shows it is working, and the product manager is told the number.
- A stop shows the user nothing new (no notice, no error) unless work was lost.
- The owner's phone, on the 2.7.0 draft: both approvals work, the one after the force-stop included; Diagnostics shows the start time and the stop count; the start time is under the number the emulator tests set. A failure is fixed before the release is published.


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

**2026-12-30T09:04:35Z**

2026-12-30: rewritten. Trial build and phone visit dropped on the owner's point; replaced by emulator stop tests in 2.7.0, stop counts in Diagnostics, and a two-minute script when the owner tries the 2.7.0 draft. Agreed by the architect and the product manager. Moved to 2.7.0.

**2026-12-31T16:58:25Z**

2026-12-31: also measure how long an event takes in the trusted process, to confirm or change its 5 second limit (docs/superpowers/plans/2026-12-31-trusted-side-split.md, Task 7; the row in docs/superpowers/specs/2026-12-29-limits-from-the-environment.md).
