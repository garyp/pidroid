---
id: pid-8msw
status: in_progress
deps: [pid-c59s]
links: [pid-vys6, pid-xnk7, pid-rlr3, pid-zb5j]
created: 2026-12-15T04:33:23Z
type: bug
priority: 2
tags: [runtime-js, phase-7c, review]
---
# Scope the tickets prompt line to the conversation that used git

The tickets prompt section shows once the git tool has worked on a folder with .tickets/, but the folder record (worked set in runtime-js/src/builtins/git/index.ts) is shared by the whole runtime, and one runtime serves every conversation, so the line appears in conversations that never touched the repo. It is also lost on a runtime restart. Found by the Phase 7c final review (2026-12-15). Fix: key the record by conversation (e.g. from the tool call's context), or derive it from the conversation's own entries.

