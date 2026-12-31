---
id: pid-6uf2
status: open
deps: [pid-qzmw]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core, runtime-js]
---
# Trusted side split 4: decide requests across the seam

Task 4 of docs/superpowers/plans/2026-12-31-trusted-side-split.md (design 4.1, 4.2, 4.5). check, authorize, allows, covered_by, the gate, ask and the item picker become events to pidroid-trusted; the kernel commits each reply after checking the revision, the facts and that the call is live. Prepared on a branch with task 5 and merged back to back. pid-ye08 plans a broker rule for a reserved job folder: agree the order with its thread first.

## Acceptance Criteria

The existing decision tests pass without an assertion changed; a permission removed, or an extension deleted, while a decision is on its way is not used; a hundred calls that file cards at once (MAX_PENDING) all get theirs, also while other calls end; when the trusted side gives no answer, no caller says that the user blocked or denied it.

