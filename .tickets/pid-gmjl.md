---
id: pid-gmjl
status: in_progress
deps: []
links: []
created: 2026-12-28T00:38:31Z
type: task
priority: 4
tags: [ui, ux]
---
# Show an opened script's result before the model-facing notice

An opened codemode script's details start with the notice written for the model ("The output of codemode below is external content ...", spec docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md, 'Untrusted content is a tool trait'), so the user reads it before the result. Show the result first (ui/lib/conversation/tool_row.dart, the expanded text output). The model's copy stays framed, and the spec says the conversation view shows the frame, so update that line if the view drops or moves it.

## Acceptance Criteria

Opening a finished script shows its result first.

