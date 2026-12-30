# Every match in a conversation search (pid-qeor)

**Goal:** a search result for message text still shows its conversation's newest match, with a `3 more matches` line
under it that opens to the other matches, newest first, each a jump to its message. The same under **Archived**.

**Decisions**

- A match is an entry (one chat item, one jump target), as the newest match already is.
- The search counts the older matches, keeping one integer per hit. It counts with what the search left of
  `SEARCH_BUDGET_CHARS`, so one search still loads no more than that and finds the same conversations, and with no
  more than `COUNT_BUDGET_CHARS`, so the results do not wait long for the count. When that runs out the line says
  `3+ more matches`.
- Excerpts are read when the line is opened, 20 at a time (`Show more`), by a second call that pages from an entry id
  with a budget of its own. Neither call's memory grows with a transcript's length. The 20 bounds one answer's size
  and the rows one tap adds.
- A conversation found by its title has no excerpt; when its messages match too, a line `3 matches in messages`
  opens to all of them.
- `pidroid:conversations` `search` and its result are unchanged. The two new functions are exports of its module that
  are not among the `pidroid:*` names (`build-config.json` `pidroidModules`), so only the core reaches them.

**New surface:** runtime entry `conversationMatches`; `searchConversations` hits gain `others` and `uncounted`; bridge
`search_conversation`, `UiConversationMatch`, `UiConversationMatches`, two fields of `UiConversationHit`. Nothing is
stored.

**Upstream:** `Tx.scanEntries` (pi-durable `dist/types.d.ts`) pages by cursor and `maxEntryId`; it has no text search.

## Tasks (test first)

1. `runtime-js`: `searchMessages` and `matchesBefore` in `src/pidroid/conversations.ts`
   (`test/conversation-search.test.mjs`); `harness-adapter.ts`, `entry.ts`.
2. Core and bridge: `parse_search`, `parse_matches`, `App::search_conversation`
   (`core/pidroid-core/tests/conversation_search.rs`); regenerate the bridge.
3. UI: the line, the opened rows, `Show more` (`ui/test/conversation_list_test.dart`); journey J14's text.
4. Emulator check with screenshots, close the ticket, `scripts/pr-checks.sh`.
