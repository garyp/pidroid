# PiDroid v2: post-v1 backlog

Features and follow-ups the owner has asked to keep for after v1. Each needs its own design and an upstream check
(latest docs and APIs) before building.

## Multiple conversations side by side (owner, 2026-11-28)

Work on several conversations at once:

- Switch back and forth between open conversations easily.
- On Android, open conversations in split-screen / multi-window, and give each conversation ("document") its own
  entry in the app switcher (Recents) instead of one entry for the whole app. Look at Android's document-centric
  Recents support (e.g. `documentLaunchMode` / `FLAG_ACTIVITY_NEW_DOCUMENT` with `FLAG_ACTIVITY_MULTIPLE_TASK`,
  `ActivityManager.AppTask`, per-task `TaskDescription`) and current multi-window guidance, and check how Flutter
  supports several activities/engines or windows.
- Later, on desktop: a separate window per conversation.

Today (plan 1d) one shell shows one selected conversation; selection and feed switching live in Rust
(`open_conversation`, one feed). This feature needs per-window selection and feeds.

## Share-in (owner, 2026-11-28)

Receiving files from other apps through Android's share sheet (ACTION_SEND / SEND_MULTIPLE). Removed in plan 1d
Task 11b; the composer's pickers stay. See the plan 1d Task 11 notes.

## Media follow-ups

- Direct media links in surfaces instead of loading every image, video and audio file through Rust (owner asked to
  discuss later).
- AVIF over about 2000 px a side gets no bitmap from the emulator's AV1 decoder through `MediaMetadataRetriever`;
  check on a phone (Pixel item 33). (`MediaMetadataRetriever` does not decode JPEG, PNG, WebP or GIF — plan 1d probe —
  so the Rust converter stays for those.)

## Upstream reports (owner may file these)

- `@a2ui/web_core`: the v1.0 `DataBindingSchema` accepts `{"path": …}` as well as `{"@path": …}`, which the v1.0
  spec and `a2ui_core` reject.
- `a2ui_flutter`: a hook to load media through the host app, so PiDroid can drop its own copy of the media widgets.

## Delete conversation (owner, 2026-11-28)

Waits for upstream Pi Durable deletion: earendil-works/pi#11026 and PR #12562 (`Harness.deleteConversations`).
Adopt it when released, with secure delete on, and delete the conversation's attachments, pins and surfaces too.
