---
id: pid-3q46
status: open
deps: [pid-xefg]
links: []
created: 2026-12-14T03:15:49Z
type: epic
priority: 1
tags: [phase-8]
---
# Phase 8: Extension surfaces and UI slots

Extensions send their own A2UI surfaces (same catalog, validation, caps, history and Home pins as render_ui), taps on them go to the extension's replay-safe onAction handler, and extensions fill named UI slots in the app (first: the conversation status line).
Background: docs/superpowers/decisions/post-v1-backlog.md, sections "Extension-owned surfaces and tap handlers" and "Extension UI slots"; docs/superpowers/decisions/v2-list.md (second pass).
Planning starts with the design ticket; plan tasks become children of this epic.

