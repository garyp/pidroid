---
id: pid-zb5j
status: open
deps: []
links: [pid-8msw, pid-xr3w]
created: 2026-12-15T15:24:49Z
type: feature
priority: 3
tags: [ui, ux]
---
# Show a conversation's missing folder as missing in the Folder row

The conversation-folder design (docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md, D6) says a folder that goes away (deleted, or its /shared tree forgotten) shows struck through with "missing" in the Folder row of the chat's model sheet (ui/lib/conversation/model_picker.dart). Not built with the folder row: the core reports the stored folder but not whether it exists. Needs an existence check (e.g. a flag on UiChatAgent from Rust's VFS) and the row's styling.

## Acceptance Criteria

A conversation whose folder was deleted shows it struck through with 'missing' in the Folder row; picking another folder works.


## Notes

**2026-12-27T11:51:18Z**

A conversation's own folder (/workspace/conversations/<date>-<conversation id>, pid-xr3w) is made again the next time a tool or prompt section uses it, so never show it as missing.
