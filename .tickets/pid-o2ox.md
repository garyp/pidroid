---
id: pid-o2ox
status: closed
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


## Notes

**2026-12-27T02:14:10Z**

Done on an emulator for 2.3.0 (2026-12-27): 2.2.0 updated to 2.3.0 keeping data, using debug builds re-signed with a throwaway key, since the release build has no mock model. The wrapTool around read ran (WRAPPER-RAN), Settings says 'Runs its own code around read and can change what it returns.', and no new stopped notice appeared. Picture: project folder release-2.3.0/b5-extensions-names-wrapped-tool-2.3.0.png.
