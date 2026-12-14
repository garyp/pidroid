---
id: pid-y68g
status: open
deps: []
links: []
created: 2026-11-28T00:00:00Z
type: feature
priority: 3
tags: [ui, android]
---
# Multiple conversations side by side

Work on several conversations at once (owner, 2026-11-28).

- Switch back and forth between open conversations easily.
- On Android, open conversations in split-screen / multi-window, and give each conversation ("document") its own entry in the app switcher (Recents) instead of one entry for the whole app. Look at Android's document-centric Recents support (e.g. `documentLaunchMode` / `FLAG_ACTIVITY_NEW_DOCUMENT` with `FLAG_ACTIVITY_MULTIPLE_TASK`, `ActivityManager.AppTask`, per-task `TaskDescription`) and current multi-window guidance, and check how Flutter supports several activities/engines or windows.
- Later, on desktop: a separate window per conversation.
- Today (plan 1d) one shell shows one selected conversation; selection and feed switching live in Rust (`open_conversation`, one feed). This needs per-window selection and feeds.
- Needs its own design and an upstream check first.
