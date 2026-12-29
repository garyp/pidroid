---
id: pid-j1tl
status: open
deps: []
links: []
created: 2026-12-29T02:26:23Z
type: bug
priority: 3
tags: [core, ux]
---
# Show one short "no connection" row for an offline send

A send made while the phone is offline shows the raw request errors as several long transcript rows plus a "Last run failed: model_error: …" footer; with Tinfoil each row is a long attestation/DNS error (seen on an emulator while retrying a skipped scheduled run, pid-i1eq). This holds for every offline send, not only scheduled runs. Product manager: one offline send should show one short "no connection" row. See core/pidroid-core/src/ui/conversation.rs (how rows and the failure footer are built).

## Acceptance Criteria

One offline send shows one short row saying there is no connection, with Retry.

