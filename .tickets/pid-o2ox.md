---
id: pid-o2ox
status: open
deps: [pid-40lr]
links: [pid-mbyo]
created: 2026-12-26T07:49:33Z
type: chore
priority: 2
parent: pid-2jly
tags: [tests, runtime-js, conversation-and-approvals]
---
# Check that an update from 2.2.0 lets a stopped tool wrapper run

Release check for the release after 2.2.0 (owner, 2026-12-26: leave it for the release rather than block PR 228 on it). Install an extension whose wrapTool execute 2.2.0 stops on the released 2.2.0 APK, update to the new build keeping data, and confirm the wrapper runs, Settings names the wrapped tools (take a picture) and no new 'Part of an extension was stopped' notice appears. The notice 2.2.0 filed stays until dismissed.

## Acceptance Criteria

Done on an emulator with the release candidate, with the picture sent to the product manager thread.

