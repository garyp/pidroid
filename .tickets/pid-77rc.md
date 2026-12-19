---
id: pid-77rc
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: chore
priority: 3
tags: [phase-8, review, core, ui]
---
# Phase 8 UI and read-path performance and robustness

Cost and robustness items, measure first where noted:
- Slot ticks ride reload_home and the watcher repeats unchanged state (core/pidroid-core/src/ui/app.rs:155); throttled to 4/s, but avoid redundant pushes.
- Several UiSlotsBuilder subscriptions (ui/lib/conversation/ui_slots.dart:28, conversation_page.dart:397): share one.
- shell setState on every live() push (ui/lib/shell.dart ~219-251); measure during streaming.
- read_ui_slots opens policy.db each tick (core/pidroid-core/src/ui/app.rs:278-295).
- The policy.db path is built in three places (ui/app.rs:286, app.rs:1020, app.rs:1346): one helper.
- The badge reader (read_waiting_conversations, ui/app.rs:434-452) does a sync read on a tokio worker, a read failure clears the badges, and it has no unit test.
Source: Phase 8 final review, 2026-12-19 (deferred minors triage, epic pid-3q46). (T4, T5, T8, T10 minors)

