---
id: pid-0okq
status: in_progress
deps: [pid-40lr]
links: [pid-7zpp]
created: 2026-12-18T23:15:15Z
type: feature
priority: 3
parent: pid-2jly
tags: [ui, ux, core, owner-observations, conversation-and-approvals]
---
# Show timestamps on conversation messages

Owner request (2026-12-18): "I'd like to see timestamps on messages so that it's easy to tell how long ago a message was sent in the conversation."

Owner correction (2026-12-18): all conversation data must live in the Pi Durable conversation, not in a parallel Rust store.

Wanted: a timestamp on each user prompt and assistant reply, showing a relative age ("5 min", "3 h") that stays current while the conversation is open, with the exact local date and time available on demand. Times survive restarts and are shown for earlier history; messages from before the feature may show none rather than a guessed value. Nothing is stored outside the conversation.

Pointers from the upstream check, so the implementer need not repeat it: Pi Durable's EntryRecord has no timestamp and no arbitrary attributes on an existing entry (data is only set when appending an entry of one's own kind; the built-in kinds are typed Entry<never> unless they carry data already). Conversation-scoped documents (defineDoc scope "conversation") are Durable-native storage tied to the conversation, and hooks cannot write inside the harness's own commit (HookApi is a DocumentReader). Rust has no Durable handle; the runtime is the writer. Check the latest pi-durable docs before deciding, in case a supported entry-metadata or writer hook now exists.

Acceptance: a sent message shows "now" and then a relative age; the reply shows its own time; reopening the app keeps the times; scrolled-back history shows them; formatting follows the phone's locale and time zone; no parallel Rust table.

