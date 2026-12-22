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
# UI and read-path performance and robustness for slots

Cost and robustness items from the final review of the extension-surfaces work. Measure before changing the ones that say so.

- Slot ticks ride `reload_home` (`core/pidroid-core/src/ui/app.rs:155`) and the watcher repeats unchanged state; pushes are throttled to 4/s (`SLOTS_PUSH_INTERVAL`, :326). Avoid redundant pushes.
- Two watchers of the same conversation's slots: `Shell._watchSlots` (`ui/lib/shell.dart:263-270`) and `UiSlotsBuilder` (`ui/lib/conversation/ui_slots.dart:73`, used once at `conversation_page.dart:397`), which also watches `live()` beside the shell's own `_liveSub`. Share one subscription.
- The shell calls `setState` on every `live()` push (`shell.dart`, `_liveSub`, about :250-251); measure during streaming.
- `read_ui_slots` (`ui/app.rs:278-296`) opens `policy.db` on each tick.
- The `policy.db` path is built in three places (`ui/app.rs:286`, `core/pidroid-core/src/app.rs:1020` and `:1346`): add one helper.
- The badge reader (`forward_list` / `read_waiting_conversations`, `ui/app.rs:434-452`) does a synchronous read on a tokio worker, a read failure clears the badges, and it has no unit test.

## Acceptance Criteria

Each item is fixed (with a measurement where it says to measure) or struck in a note with the reason; the badge reader has a unit test.
