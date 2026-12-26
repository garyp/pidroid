---
id: pid-mbyo
status: closed
deps: [pid-40lr]
links: [pid-tv97, pid-uh8i, pid-o2ox]
created: 2026-12-25T22:14:45Z
type: feature
priority: 2
parent: pid-2jly
tags: [security, runtime-js, conversation-and-approvals]
---
# Let an installed extension's wrapTool run code around another tool

Since 2.2.0 (pid-tv97) an installed extension's wrap of a tool it does not define loses its execute, which also blocks timing, retry, caching and output wrappers (Pi Durable README, 'Extensions'). Let the wrapper run, give the original tool only the approved input, and keep the call's approval away from the wrapper's own code. Owner, 2026-12-25: 'Start looking into it now, but ship it in the release after 2.2.0.' Plan: docs/superpowers/plans/2026-12-25-wrapped-tool-execute.md. Nothing from it merges before 2.2.0 is released.

## Acceptance Criteria

A wrapper around another extension's tool can time, retry, cache and change output; the original never runs with other input; the wrapper's own code cannot use the call's approval; tests cover each.


## Notes

**2026-12-25T22:15:29Z**

Planned for the release after 2.2.0, not part of pid-40lr: no code, app doc or spec change merges before 2.2.0 is released. The plan is on branch claude/project-thread-1ua7fg until then.

**2026-12-25T22:16:01Z**

Product acceptance (2026-12-25): accepted, with three additions: show in Settings which tools an extension wraps; keep the 'Part of an extension was stopped' notice only for what stays refused; a release-note line and an emulator run of an update from 2.2.0. Release note: 'An extension can again run its own code around another tool, for example to time or retry it. The tool still gets only what you approved.' Send the PR to the product manager thread with the product choices listed.

**2026-12-25T23:36:54Z**

2026-12-25: built and in review. Before merging: wait for the 2.2.0 release, then check on an emulator that an extension installed on the 2.2.0 release APK, whose wrap was stopped, works after updating to this build (product acceptance addition 3; not done, because 2.2.0 is not released yet). The Inbox notice 2.2.0 filed stays until dismissed.

**2026-12-25T23:37:57Z**

2026-12-25: product accepted PR 228 at 8166be03. Before merge, after 2.2.0: (1) emulator update from the released 2.2.0 APK with a picture of the Settings row naming the wrapped tools, sent to the product manager thread; (2) scripts/test.sh on the final commit. Leave 2.2.0's 'stopped' Inbox notice alone.

**2026-12-26T07:49:43Z**

2026-12-26, owner: the update check from 2.2.0 moves to the release (pid-o2ox) and no longer blocks the merge; a full scripts/test.sh run is not required. Merge after 2.2.0, with the PR's CI checks green (or the affected tests rerun locally on the final commit).

**2026-12-26T14:54:59Z**

2026-12-26: 2.2.0 published. Rebased on main; format, runtime-js, workspace (quick tier) and Flutter checks passed locally. Merged in PR 228. Release note: 'An extension can again run its own code around another tool, for example to time or retry it. The tool still gets only what you approved.' The update check from 2.2.0 is pid-o2ox.
