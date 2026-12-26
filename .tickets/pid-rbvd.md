---
id: pid-rbvd
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-25T13:46:54Z
type: task
priority: 3
parent: pid-2jly
tags: [core, ux, conversation-and-approvals]
---
# Remove the source-folder 'behind' Inbox item once the folder is current

After the user or agent brings /files/repos/pidroid up to date, the Inbox item filed by core/pidroid-core/src/jsbuild/follow.rs stays until dismissed and then says something untrue (product acceptance of PR 214, pid-rl03).


## Notes

**2026-12-26T17:07:28Z**

The item goes once the folder's HEAD has the shipped commit, checked when the conversation list changes. Desktop test (source_follow.rs); not shown on an emulator, which needs an app update to make the folder behind.
