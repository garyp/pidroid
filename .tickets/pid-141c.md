---
id: pid-141c
status: closed
deps: []
links: []
created: 2026-12-27T12:25:32Z
type: task
priority: 2
tags: [core, runtime-js, release-2-4]
---
# Record heap use and running work when the agent runtime hits a limit, and include it in bug reports

pid-jm8t could not be diagnosed: a bug report holds one conversation's data and no sign of what held the heap. When the runtime is replaced for a heap or CPU limit, keep the limit, heap bytes in use, the call that observed it and the kinds of tasks and tools running (no conversation text or arguments), and include these records in the bug report.

## Acceptance Criteria

A bug report made after a forced heap limit shows the record, with a test.


## Notes

**2026-12-27T15:58:16Z**

Product manager (2026-12-27): P2 in 2.4.0. Contents agreed: which limit, heap in use and the cap, the runtime call that noticed it, running task counts by kind, built-in tool names only. No conversation text, file contents, repository names, addresses, or MCP or extension tool names. Required: every place that says what a bug report contains (export screen, docs) says so in plain words, e.g. 'what the assistant was running when it ran out of memory or time (counts and built-in tool names, no content)'; if there is no such list, say so in the notes. The file keeps only events since the last report or a small fixed number. Acceptance: the text of one real entry from an emulator and a screenshot of the screen line.

**2026-12-27T18:59:50Z**

Built: runtime-limits.jsonl (last 10 hits, app-wide) in the data directory, added to the bug report as runtime/limits.jsonl. Own choices: a fixed count rather than since the last report; an extension's task kinds and tools are counted as other; tool names added to a built-in by a self-modified build are recorded as built-in. The export dialog is the only place that lists what a report holds.
