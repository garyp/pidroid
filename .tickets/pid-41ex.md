---
id: pid-41ex
status: in_progress
deps: [pid-tavn]
links: []
created: 2026-12-28T11:57:02Z
type: task
priority: 1
tags: [docs, tooling, release-2-5]
---
# Have the architect review new core and public surface from the full design and final diff

2.4.0 retrospective. In 2.4.0 the feature threads asked the architect with a short summary framed as their own questions, mostly after the design was drafted, and got an answer within minutes. The questions were narrow: the second waiting-on-the-user path was compared with dialogs, not with approval cards, and askerName (a key only built-ins may set) was accepted twice. Diff reviews happened for PRs #281 to #285, mostly after the coordinator asked for them, and none for #288, #297 (permission APIs) or #302 (past conversations), where the private type import arrived. The architect stayed silent when it had no objection, so a missing review looked like a pass.

Rule: work that adds or changes a core mechanism, a pidroid:* export, a manifest key, a host function, a permission or grant kind, or a stored format
- sends the architect the whole design before building, not a summary;
- lists the new surface in the PR description, and the architect reads that part of the diff and answers, yes or no, before the merge;
- if the architect wrote the design, a fresh reviewer without that context checks it against docs/architecture.md (pid-tavn);
- is listed for the owner in the project chat when the design is agreed, as information, without waiting for an answer.

Other work needs none of this. The import boundary is pid-i732's build check.

## Acceptance Criteria

The rule is where threads read it (CLAUDE.md or the tickets skill) and the Software architect thread has been told.

## Notes

**2026-12-28T12:00:42Z**

Product, 2026-12-28: P1, straight after pid-tavn; it covers the rest of 2.5.0's core and public-surface work (pid-50fs, pid-fics, pid-omnu, pid-5sk5).
