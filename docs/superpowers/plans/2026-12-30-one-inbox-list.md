# One Inbox list (pid-fixt, part 4)

Design: `docs/superpowers/specs/2026-12-29-waiting-on-you-design.md`, sections 5.1, 5.6, 11 and 12. Nothing the user
sees changes.

## Decisions

- `UiInbox` is `{ asks, notices, skills, source }`. `UiAsk` is as in section 5.1; `UiQuestion` goes.
- Rust lists approvals (oldest first), then dialogs (newest first), then reviews (oldest first). The Inbox page still
  shows approvals newest first, so the chat keeps reading them oldest first without a sort of its own.
- A failed read of approvals, notices, dialogs or reviews publishes nothing and tells the platform nothing. Skill
  proposals and the source card are held in memory and cannot fail to read.
- Widget keys keep `question:`, and so do the channel id and the words "has a question".

## Steps

1. Core test: a dialog that cannot be read leaves the Inbox and the alerts as they were. See it fail.
2. Core: `UiAsk`, `UiInbox.asks`, `read_dialogs`, keep-last on every read error, the renames and the tests.
3. Regenerate the bridge.
4. Flutter: the Inbox page's one loop, `overlay` over `asks`, the badge, the link dialog; tests, with one of all three
   kinds in order.
5. `scripts/pr-checks.sh`, then the journeys that cover the Inbox.
