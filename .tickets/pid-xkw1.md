---
id: pid-xkw1
status: in_progress
deps: []
links: []
created: 2026-12-29T14:59:29Z
type: feature
priority: 3
tags: [release-2-7, ui, ux, owner-observations]
---
# Show elapsed time for tool calls, scripts and thinking, and the total when each finishes

Owner, 2026-12-29: "Feature request: show elapsed time for tool calls, scripts, thinking, etc while they're in progress. And show total time taken once each one completes. Low priority."

Product requirements (product manager, 2026-12-29):
1. While a tool call, a script, thinking or a model reply is running, its row shows the time since it started, counting up. Short steps show nothing until about a second has passed, so quick ones do not flicker.
2. When it finishes, the row shows the total time taken, small and after the row's other text. A folded run of steps shows the total for the run; opening it shows each step's own time (owner decision 37).
3. Time spent waiting on the user (an approval or a question) is not counted as the step's work, or is shown apart from it, so a slow answer does not read as a slow tool.
4. The times survive a restart: a finished step keeps its total, and a step still running after a restart keeps counting from its real start.
5. Steps that ran before the update show no time. No guessed values.
Low priority by the owner's word; ranked for 2.7.0 after the work already there, and may slip.

## Acceptance Criteria

On an emulator: a running tool call and a running script count up, each finished step shows its total, a folded run shows the run's total, and an approval wait is not counted as the tool's time.

