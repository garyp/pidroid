---
id: pid-dmog
status: closed
deps: []
links: []
created: 2026-12-28T01:33:48Z
type: chore
priority: 1
parent: pid-brni
tags: [docs, release-2-5]
---
# Name the extension break in the 2.5.0 release notes

When 2.5.0's changelog is written (docs/release/checklist.md, Changelog), say under For you: extensions written for an older PiDroid are turned off; ask the assistant to update them. That is one that calls registerCommand, onAction or a top-level setSlot, or exports a model provider or permissions by name; tool-only ones keep working. Source: docs/superpowers/specs/2026-12-27-extension-objects-design.md §4.5 (pid-w3eh).

## Acceptance Criteria

docs/CHANGELOG.md's 2.5.0 entry names the break


## Notes

**2026-12-28T10:34:21Z**

2026-12-28: the same entry also names the permissions change of pid-50fs: an extension that used 2.4.0's named permissions (namedRequest) is turned off with the others, and the user's stored permissions carry over.

**2026-12-28T15:40:26Z**

pid-hep8: name in the notes, in plain words, that scripts which read these tools' results as text need updating (scripts now get objects).

**2026-12-28T19:24:15Z**

pid-hep8: the github tool is one of the tools whose results scripts now get as objects.

**2026-12-28T22:39:16Z**

pid-fics: name in the notes the new extension APIs (pidroid:files, the pidroid:device helpers, pidroid:time, pidroid:images), that extensions can read the phone's time zone without a permission, and that installed extensions can compute device requests.

**2026-12-29T01:45:09Z**

pid-hep8: git is one of them too: scripts get {result, truncated} instead of the JSON text.

**2026-12-29T05:40:21Z**

The 2.5.0 changelog entry names the break, under For you, "Before you update".
