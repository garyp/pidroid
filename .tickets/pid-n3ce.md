---
id: pid-n3ce
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: task
priority: 3
tags: [phase-8, review, core, runtime-js, security, design]
---
# Attribute pidroid:ui calls made inside run handlers by the run's lease

Two attribution gaps within the documented trust model (extension-ui.md 'Trust'): the run's route token is in plain text in the task input, and pidroid:* calls made inside handlers (setSlot, updateSlot) are attributed by the module's claim rather than by the run's lease (spec §5.7). To do better, give RunContext a Durable Context (or accept ctx.signal) in setSlot/updateSlot so the lease attributes the call. Needs a short design first. Source: Phase 8 final review, 2026-12-19 (deferred minors triage, epic pid-3q46). (T7 minor; final-review Recommendations)

