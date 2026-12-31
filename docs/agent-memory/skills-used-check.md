---
name: Checking the "Skills used" list
description: before merging, compare the PR's Skills used list with the session's Skill tool calls (list_events, kinds assistant)
last-checked: 2026-12-31
---

A PR's "Skills used" list is self-reported. The thread that merges compares it with the transcript first:

1. Call `list_events` (claude-code-remote) with the session id (in the session's URL), `kinds: ["assistant"]` and
   `limit: 100`. Page back with `before_id` set to `first_id` while `has_more` is true.
2. Collect the `tool_use` blocks named `Skill`; `input.skill` is the skill.
3. A skill the list marks "invoked" needs such a call. One marked "read" needs a `Read` of its `SKILL.md` instead.
4. Where the list and the transcript differ, invoke and follow the missing skill, or correct the list.

It is not verified that the events include subagents' tool calls: where a subagent's skill has no call, its report
is the only evidence.
