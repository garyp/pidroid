---
id: pid-0ax0
status: open
deps: []
links: []
created: 2026-12-27T04:26:46Z
type: task
priority: 3
parent: pid-tg2e
tags: [core, docs, release-2-4]
---
# Say in the 2.4.0 release notes that ask-user and ask_user are taken

The built-in ask-user extension (pid-qyw0) reserves the name `ask-user` (core/pidroid-core/src/ext/mod.rs, is_reserved_name) and the tool name `ask_user` (runtime-js/src/extensions.ts). An extension installed under 2.3.0 with either name is turned off or fails to load after the update. Check what the user sees in that case and mention it in the release notes if it needs it.

## Acceptance Criteria

The behaviour after the update is checked and the release notes cover it.


## Notes

**2026-12-27T15:18:01Z**

Product, 2026-12-27: stays in 2.4.0 as a release step. The release thread checks on the 2.3.0 fixture or an emulator what the user sees when an installed extension is named ask-user or has a tool ask_user, and the changelog's 'For you' says it in one line, like the delete, move and github line in 2.3.0.
