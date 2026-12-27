---
id: pid-er1p
status: closed
deps: []
links: []
created: 2026-12-26T18:21:16Z
type: bug
priority: 2
tags: [tests, tooling, conversation-and-approvals, release-2-4]
---
# share_own_change sometimes fails its first push on the emulator

Two of five run.cloud runs on 2026-12-26 (pid-gbuu branch) failed with 'the branch is not the commit <oid>'. The mock GitHub logged GET info/refs?service=git-receive-pack but no POST git-receive-pack, so the push ended before the upload; the git tool's error text was not captured (the journey does not check the push result). Passing runs before and after used the same code. Next step: make the journey check the push output and keep the error, then diagnose (mock, tunnel, or git push).


## Notes

**2026-12-26T20:47:52Z**

Cause: the test setup. The tunnel to the emulator runs over adb, and the adb transport sometimes drops while the first push's 8 MB upload crosses it (logcat: 'adbd: host-17: connection terminated: write failed', under 1 s before the app's error 'error sending request ... connection closed before message completed'). Seen in all 3 failing runs whose logcat was kept (idle-close runs aside); in none of the passing ones. The mock saw no POST or a cut-off one. Natural failures on 2026-12-26: 3 of 10 runs with the journey keeping the error (plus 2 of 5 earlier, logcat not kept). Not the app.

A second, separate hazard in the mock is fixed: it closed idle connections after about 6 s, and a close crossing the next push fails the same way (reproduced with a 0.7 s idle close). The journey now fails with the push's own error.

Left open at P3: the adb drop itself. Options: retry the push once in the journey on that error (the push never reached the mock), or make the upload smaller by seeding the mock with the device's base commit.

**2026-12-27T02:14:11Z**

Recurred in the 2.3.0 release checks (share_own_change, 2026-12-27) and passed on rerun.

**2026-12-27T11:01:15Z**

2.3.0 retrospective: this and pid-j4o5 each forced journey reruns during the 2.3.0 release checks. Suggest ranking it with the release tooling work for 2.4.0.

**2026-12-27T11:02:23Z**

Product ranking, 2026-12-27 (2.3.0 retrospective): in 2.4.0. Raised to P2 with pid-j4o5: both forced journey reruns in the 2.3.0 release checks, so fix both before the 2.4.0 release checks.

**2026-12-27T13:05:01Z**

Fixed: share_own_change fetches before it pushes, so the push sends about 11 KB instead of 8.4 MB (the seeded folder has no origin/HEAD, so the whole tree went up) and the adb link no longer gets the upload that dropped it. The drop itself is run.cloud's adb tunnel, not fixable here. The journey's checks are unchanged; it no longer sends a large pack through the app's egress. The mock serves only the checkout's branch, so the fetch stays small. 4 of 4 full runs passed, no 'write failed' in logcat. Product follow-up filed: pid-koxy.
