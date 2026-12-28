---
id: pid-oto7
status: in_progress
deps: []
links: [pid-xa82]
created: 2026-12-28T10:34:21Z
type: task
priority: 2
parent: pid-brni
tags: [core, ui, release-2-5]
---
# Remove askerName: name a tool's question from the call, not from a manifest key

Owner, 2026-12-28: "what is askerName for?" It is a package.json key only the built-in ask-user may use, so the question header reads as the assistant; that is special knowledge of one extension in the core (owner decision 35). Rust already knows whether a dialog came from a tool call (from_tool, core/pidroid-core/src/ui_runs.rs). Derive the header from that for every extension, for example 'Assistant asks' with the extension named for an installed one, and delete the key. No stored data or public API depends on it. Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 1. Product: the built-in's question must still read 'Assistant asks' as today; an installed extension's must name the extension, so it cannot pass as the app.

## Acceptance Criteria

The key is gone; a built-in question and an installed extension's question both show the right header on an emulator; product review of the header wording.


## Notes

**2026-12-28T12:25:15Z**

Implemented on claude/project-thread-rxu9pv. A built-in tool's question: 'Assistant asks' / 'Assistant has a question'. An installed one: 'Assistant (<name> extension) asks' / '... has a question'. A command or tap dialog: '<name> asks'. Waiting on code review and product review of the wording.

**2026-12-28T12:57:06Z**

Review rulings applied: a command or tap dialog is headed '<name> extension asks' for every extension; a header too tall for the dialog's cap scrolls with it. The gap through executeTool and argument rewriting is pid-xa82.
