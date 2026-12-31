---
name: Checking the "Skills used" list
description: before merging, compare the PR's Skills used list with the session's Skill tool calls (list_events, kinds assistant)
last-checked: 2026-12-31
---

A PR's "Skills used" list is self-reported. The thread that merges compares it with the transcript first:

1. Call `list_events` (claude-code-remote) with the session id (in the session's URL), `kinds: ["assistant"]` and
   `limit: 100`. Page back with `before_id` set to `first_id` while `has_more` is true, to the start of the work. Pages
   run to 80 KB: give the job to a cheap agent, and parse the saved results with a script.
2. Collect the `tool_use` blocks named `Skill`, the commands and `Read`s of a `SKILL.md`, and the `Agent` prompts.
   Subagents' calls are included, marked with `parent_tool_use_id`.
3. A skill the list marks "invoked" needs a `Skill` call that succeeded (results are in `user` events: "Unknown skill"
   is a failure). One marked "read" needs the whole file read, before the work it governs.
4. Where the list and the transcript differ, invoke and follow the missing skill, or correct the list.
