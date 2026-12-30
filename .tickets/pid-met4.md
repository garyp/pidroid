---
id: pid-met4
status: closed
deps: []
links: []
created: 2026-12-29T21:30:41Z
type: bug
priority: 3
tags: [release-2-6, ux]
---
# Say update notices without 'rebase' or the tag name

The update notices for an unchecked or failed carry-over of own-code changes still say 'rebase' and name the release tag. Word them like the conflict notice (pid-9r3c, ui/inbox.rs): plain words for the user, the tag only for the assistant.


## Notes

**2026-12-30T08:56:01Z**

Unchecked and failed notices are worded like the conflict one, under its title; no 'rebase' or tag. The assistant gets the tag from the source folder's note.

**2026-12-30T09:31:45Z**

Edited files read 'The edited file is X.' or name at most three and a count; the failed notice leaves out the reason, which can name internals.
