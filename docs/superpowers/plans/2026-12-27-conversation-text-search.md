# Conversation Text Search Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** The Chats list finds conversations by what was said in them, title matches first (pid-xc34).

**Architecture:** The scan now inside the `past-conversations` built-in moves under `pidroid:conversations`
(`runtime-js/src/pidroid/conversations.ts`). The built-in calls it through that module; the list calls a runtime
export that Rust passes through. Rust never reads Pi Durable's stored format.

**Tech Stack:** Pi Durable 1.12.0 (`Tx.scanEntries`; it has no text search), flutter_rust_bridge, Flutter.

**Spec:** `.tickets/pid-xc34.md`, plus the product manager's choices below.

## Global Constraints

- Searched: user and assistant messages (`said`): no tool output, thinking or extension-sent messages.
- Case is ignored. The list: every word of the query is somewhere in the same message (title: in the title), in any
  order. The assistant's tool keeps its exact phrase.
- The excerpt is about 200 characters around the match, from the **most recent** matching message, with the matched
  words bold, plain text in an `AgentContentFrame`, two lines, prefixed `You: ` or `Assistant: `.
- A conversation matching by title and text appears once, in the title group, without an excerpt.
- The title group has a heading only while the "In messages" group shows.
- Both groups keep the list's order (pinned first, then most recently updated).
- Text search starts at 2 characters, 300 ms after typing stops. Lines: `Searching messages…`,
  `Couldn't search message text.`, `Only part of your history was searched.`, `No conversations match.` (the last one
  only once the text search is over).
- No redaction and no permission card for the user's own search. No new host function or stored data.
- Don't change `versionName` or the 2.4.0 changelog entry.

## Review Focus

- A newer query while a search runs: the older result must never replace the newer one.
- A query with regex characters (`a.c`, `(`), only spaces, or over 200 characters: literal, and never an error line
  for a blank one.
- The runtime not answering (not running, restarting, closed): title results stay with `Couldn't search message text.`, no dialog.
- A message holding bidi or control characters: the excerpt is cleaned in Rust as titles are.
- A huge history: bounded by the search budget, and the screen says it was partial.

---

### Task 1: The search in `pidroid:conversations`

**Files:**
- Modify: `runtime-js/src/pidroid/conversations.ts`, `runtime-js/src/builtins/past-conversations/index.ts`,
  the module's declarations in `runtime-js/agent-docs` / `modules.d.ts` as for its other functions
- Test: `runtime-js/test/past-conversations.test.mjs` (stays green unchanged), `runtime-js/test/conversation-search.test.mjs`

**Interfaces (produces):**

```ts
export type SearchReader = Pick<DocumentReader, "snapshot"> & { commit<T>(run: (tx: Tx) => Promise<T>, context: Context): Promise<T> };
export type Match = { conversation: ListedConversation; title: string; said?: { who: "user" | "assistant"; excerpt: string } };
export type SearchOptions = {
  limit: number;
  /** Which of a conversation's matching messages gives the excerpt. */
  pick: "first" | "latest";
  /** Applied to a title or a message before it counts as a match and before an excerpt is cut. */
  clean?: { title(text: string): Promise<string>; text(text: string): Promise<string> };
  /** A conversation whose title is not matched and, with `before`, only its entries older than that one. */
  bound?: { id: string; before?: EntryId };
  /** Checked between scan pages; a true answer ends the search with what it has. */
  superseded?: () => boolean;
};
search(reader: SearchReader, words: string[], context: Context, options: SearchOptions):
  Promise<{ matches: Match[]; more: boolean; unsearched: boolean }>;
```

`SEARCH_BUDGET_CHARS`, `EXCERPT_CHARS`, `cost`, `entries`, `boundary` and `excerpt` move here. A title match skips
the body scan. `pick: "latest"` scans `order: "descending"` and stops at the first match; `"first"` scans ascending.
An excerpt is centred on the first matched word.

- The loop gives up the event loop between scan pages, so a running turn keeps streaming (pid-zupe's CPU slice).
- The agent docs for the module say an extension tool that searches declares a permission for it.

- [ ] Write the failing tests: a search of a large history while a turn streams, which finishes its reply; every word in one message matches in any order, words split over two messages do not;
  `latest` returns the newest matching message; regex characters are literal; tool output and extension messages are
  not found; `superseded` ends the scan.
- [ ] Run `node --test test/conversation-search.test.mjs`: fails, `search` is not exported.
- [ ] Implement; make `past-conversations` use it (`words: [query]`, `pick: "first"`, `limit: MAX_MATCHES`, its
  redaction as `clean`, its own conversation as `bound`).
- [ ] Both test files pass; commit.

### Task 2: The runtime export and the Rust pass-through

**Files:**
- Modify: `runtime-js/src/harness-adapter.ts`, `runtime-js/src/entry.ts`, `core/pidroid-core/src/agent.rs`,
  `core/pidroid-core/src/ui/app.rs`, `core/pidroid-core/src/ui/api/mod.rs`, `ui/api/types.rs`, FRB generated code
- Test: `core/pidroid-core/tests/conversation_search.rs`

**Interfaces (produces):**
- JS `searchConversations(query: string): Promise<{ hits: { id: string; who?: "user"|"assistant"; excerpt?: string }[]; partial: boolean }>`:
  words are the query split on white space (empty query or over 200 characters: no hits), `limit: 50`,
  `pick: "latest"`; each call supersedes the one before it; `partial` is `more || unsearched`.
- Rust `api::search_conversations(query: String) -> Result<UiConversationSearch, UiError>` with
  `UiConversationSearch { hits: Vec<UiConversationHit>, partial: bool }`,
  `UiConversationHit { id: String, who: Option<String>, excerpt: Option<String> }`; Rust bounds the hits to 50; the excerpt loses
  `card_unsafe` characters and is capped as `clean_title` does.

- [ ] Failing Rust test: a phrase only in a mock assistant reply finds the conversation with an excerpt; a bidi
  character is stripped; a blank query returns nothing.
- [ ] Implement; regenerate the bridge; the test passes; commit.

### Task 3: The list page

**Files:**
- Modify: `ui/lib/conversation/conversation_list_page.dart`, `ui/lib/gateway/gateway.dart`,
  `ui/lib/gateway/rust_gateway.dart`, `ui/test/fake_gateway.dart`
- Create: `ui/lib/conversation/conversation_search.dart` (word matching, the debounced search state, the bold
  excerpt), so the page only lays out
- Test: `ui/test/conversation_list_test.dart`

**Interfaces (consumes):** `Gateway.searchConversations(String query) -> Future<UiConversationSearch>`.

- [ ] Failing widget tests, one each: title group above "In messages" with a bold excerpt; a double match appears
  once without an excerpt; no heading with title results only; `Searching messages…` then `No conversations match.`;
  failure keeps title rows and shows the failure line; `partial` shows its line; a late older answer is ignored;
  one character does not call the gateway.
- [ ] Implement; tests pass; commit.

### Task 4: Close

- [ ] `docs/testing/user-journeys.md` entry; ticket for opening at the matched message (P3, ux); close pid-xc34.
- [ ] Code review, `scripts/pr-checks.sh`, run.cloud emulator run with the six screenshots, product acceptance, PR.
