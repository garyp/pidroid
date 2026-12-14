---
name: Commits and generated code
description: Commit by path; never stage build output or format generated code; no mass deletions
last-checked: 2026-12-14
---

- Commit by explicit path, never `git add -A`. Never stage `runtime-js/dist` (build output).
- Never `dart format` generated code: `*.g.dart` and `ui/lib/src/rust`.
- No sed or regex mass deletions on source; edit with exact replacements.
