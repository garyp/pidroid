# Archive conversations (pid-5ncb): plan

Design: `docs/superpowers/specs/2026-12-30-archive-conversations.md`. One pull request; each task test first.

1. **Runtime.** `archived?: true` on `ConversationMeta`; `setMeta` sets and deletes it; `push` sends it; `newest`
   prefers a conversation that is not archived; `admitNow` passes `touch` the flag that clears it.
   `pidroid:conversations`: `ListedConversation.archived`, `search` scans archived ones last; both tools say which are
   archived; `agent-docs/docs/extensions.md`.
   Tests: `conversation-meta`, `conversation-search`, `past-conversations`.
2. **Core.** `ConversationsPush` row, `UiConversationMeta.archived`, `set_conversation_meta(.., archived)` in
   `ui/api`, `ui/app.rs`, `agent.rs`, `jni/debug.rs`; regenerate the bridge.
   Tests: `conversations.rs` (restart, send unarchives, cold start, approval in the Inbox), `backup.rs` (backup and
   restore, the 2.5.0 fixture).
3. **UI.** Sheet and menu actions with Undo, drawer filter, chip, search section, the line above the composer.
   Widget tests for each.
4. **Emulator.** The ticket's acceptance criteria and screenshots.
