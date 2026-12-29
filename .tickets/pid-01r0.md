---
id: pid-01r0
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-7]
---
# Size model context and output limits from the model

Compaction token settings ignore the model's context window, so small local or custom models likely overflow (inferred, not run), and custom models are capped at 16,384 output tokens with no notice when a reply is cut. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Verified against a small-window and a large-window model; a cut reply is shown as cut.

