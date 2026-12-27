---
id: pid-0ax0
status: closed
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

**2026-12-27T15:38:30Z**

Checked 2026-12-27 with a temporary core test on main's code (not committed): three installed extensions with 2.3.0's tests stamp, one renamed to ask-user in the store, one with tool ask_user (greeter's files and tests), one unrelated; two starts. Both clashing ones are turned off and the unrelated one loads. Each gets one ExtensionFailed notice (card 'An extension was turned off', '<name> <version>: <reason>') and the same text as its load error; files are kept; turning it on again is refused with the same reason. ask-user: 'PiDroid now has its own extension called ask-user, so yours is off. Its files and data are kept. Ask the assistant to install it under another name.' ask_user: 'it failed to load: PiDroid has its own ask_user tool. Ask the assistant to rename this extension's tool and install it again.' (after its tests pass again). No emulator run: the card shows the core's text. The changelog line is in the 2.4.0 draft (/mnt/project-files/release-2.4.0/changelog-draft.md).
