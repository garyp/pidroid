---
id: pid-0v8l
status: in_progress
deps: []
links: []
created: 2026-12-24T17:50:39Z
type: task
priority: 1
parent: pid-40lr
tags: [tests, release-ci, core, daily-reliability]
---
# Check the 2.1.0 to 2.2.0 upgrade on an emulator before releasing 2.2.0

Product review of PR 188 (2026-12-24). The upgrade of a 2.1.0 install and the restart of a skill proposal have only unit tests. Before 2.2.0 is released:
- Update a 2.1.0 install to a 2.2.0 build on an emulator: the data opens and a pending extension proposal can still be answered.
- On the same build, a pending skill proposal survives a force stop (package app.pidroid.debug for debug builds).
- Capture core/pidroid-core/tests/fixtures/datadir-2.1.0/ from the v2.1.0 tag (bash scripts/capture-datadir-fixture.sh 2.1.0) and test that it opens.
docs/release/checklist.md section 3 captures a fixture only for the first release; fix that line so every release captures one.

## Acceptance Criteria

Both emulator checks done, the datadir-2.1.0 fixture committed with a test that opens it, and the checklist line fixed.


## Notes

**2026-12-24T18:31:31Z**

Also (product review of PR 189): install a change to PiDroid's own code on 2.1.0, update to the 2.2.0 build, and check it is carried over and still runs.

**2026-12-24T23:42:22Z**

Also (product review of PR 197): on the updated release build, leave a draft with text and an attachment, kill the app, reopen it, and check that both are there.

**2026-12-25T13:02:45Z**

policy.db is now version 16 (approvals.input_digest, pid-tv97): the upgrade check covers it too.
