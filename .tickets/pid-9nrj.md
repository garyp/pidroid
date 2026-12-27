---
id: pid-9nrj
status: closed
deps: []
links: [pid-xr3w]
created: 2026-12-27T13:45:29Z
type: chore
priority: 2
tags: [ui, ux, tests, review, release-2-4]
---
# Tidy up loose ends in per-conversation folders

Deferred review findings from the per-conversation folder work (pid-xr3w).

- ui/lib/app_catalog.dart (_isOwnFolder) repeats the folder name pattern of runtime-js/src/conversation-folder.ts, and no test ties the two, so a change to one could silently show the own folder in the stats line.
- The Folder dialog (ui/lib/conversation/model_picker.dart) truncates the own folder path before its unique part.
- After switching a conversation away from its own folder, the path has to be typed to return to it; the dialog no longer offers it.
- Each "New conversation" tap leaves an empty conversation and an empty folder behind.

## Acceptance Criteria

Each item is fixed or deliberately dropped with a note.


## Notes

**2026-12-27T14:26:52Z**

Done: the own folder is recorded in the conversation's list row and offered by folder_choices; it is made at first use, not at creation (conversations with messages but no files still leave an empty one, accepted); the Folder row and dialog shorten a long path before its end; a runtime-js test ties the name pattern in ui/lib/app_catalog.dart to conversation-folder.ts.
