---
id: pid-u6m1
status: open
deps: []
links: []
created: 2026-12-14T03:15:49Z
type: epic
priority: 3
tags: [phase-3]
---
# Phase 3: On-device models (deferred)

Local models and the separate inference process. Deferred: needs the owner's physical device. Lessons from v1 for spec §7.5 are in docs/superpowers/decisions/post-v1-backlog.md ("Phase 3 (local models) lessons"): the NPU path needs <uses-native-library> for libedgetpu_litert.so; a model is ready when its file matches the SHA-256 recorded at download; the agent prompt needs about 8K context.

