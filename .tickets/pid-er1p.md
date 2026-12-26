---
id: pid-er1p
status: in_progress
deps: []
links: []
created: 2026-12-26T18:21:16Z
type: bug
priority: 2
tags: [tests, tooling, conversation-and-approvals]
---
# share_own_change sometimes fails its first push on the emulator

Two of five run.cloud runs on 2026-12-26 (pid-gbuu branch) failed with 'the branch is not the commit <oid>'. The mock GitHub logged GET info/refs?service=git-receive-pack but no POST git-receive-pack, so the push ended before the upload; the git tool's error text was not captured (the journey does not check the push result). Passing runs before and after used the same code. Next step: make the journey check the push output and keep the error, then diagnose (mock, tunnel, or git push).

