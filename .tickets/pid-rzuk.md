---
id: pid-rzuk
status: closed
deps: []
links: []
created: 2026-12-31T15:57:04Z
type: chore
priority: 1
tags: [tooling, docs, release-2-7]
---
# Keep threads responsive and cheap while long commands run

2.6.0 retrospective (pid-fjb4). (1) A foreground subagent blocks its thread: in the git scaling thread one ran 141 minutes (12-30, about 17:47-20:40); a GitHub notification queued at 18:39 was read at 20:40. (2) Waits over 5 minutes expire the subagent's prompt cache: in the sampled transcript pages of that thread, 5.9M of 6.4M subagent cache-write tokens were full rewrites after such gaps; the session cost estimate was $347, mostly Opus, although AGENTS.md says to use Sonnet for routine work (that 141-minute merge-and-check agent ran on Opus). (3) Fixed sleeps hid early failures: in the npm thread, rustfmt failed at 04:38 on 12-30 and was seen at 04:58, then a doc test was seen late at 05:28. Proposed guidance: run long-check and merge agents in the background, on Sonnet, with a fresh small context; wait on an exit marker (until loop) with polls under 5 minutes, never a fixed long sleep.

## Acceptance Criteria

AGENTS.md or agent memory gives the waiting pattern, and pr-checks.sh makes completion easy to wait on.


## Notes

**2026-12-31T16:44:51Z**

docs/agent-memory/long-commands.md and AGENTS.md (Testing cadence) give the waiting pattern; scripts/pr-checks.sh ends each run with PR_CHECKS_EXIT=<status>.
