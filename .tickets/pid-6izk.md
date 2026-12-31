---
id: pid-6izk
status: in_progress
deps: []
links: [pid-yt4u]
created: 2026-12-31T15:57:04Z
type: chore
priority: 1
tags: [tooling, docs, release-2-7]
---
# Check that agents really use the superpowers skills

2.6.0 retrospective (pid-fjb4). Before the setup-script fix (12-31, about 05:17) the Skill tool answered Unknown skill in running threads. In sampled transcripts of the git, review, UI and time-zone threads no Skill call was found, and sampled subagent prompts did not name skills. Threads started after the fix can invoke them (device checks thread, 09:49). The retrospective's own analyst brief only allowed a skill and three of four analysts used none, so naming skills in the prompt still gets forgotten. A PR's Skills used list is self-reported. Proposed: before merging, a thread checks its list against the session's Skill tool calls; the coordinator spot-checks one PR per thread with a small cheap agent reading list_events (kinds assistant) for name Skill. Session transcripts were not found as files in the container, so a local script is not an option.

## Acceptance Criteria

A described check exists and has been run on at least one merged PR.


## Notes

**2026-12-31T16:44:51Z**

The check is described in docs/agent-memory/skills-used-check.md. Open: run it on a merged PR, and see whether list_events includes subagents' tool calls.
