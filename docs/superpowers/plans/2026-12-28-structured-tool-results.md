# Structured tool results, first group (pid-hep8)

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:test-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** `search_conversations`, `read_conversation`, `grep`, `find`, `ls`, `schedule_list`, `web_search`,
`tinfoil_web_fetch` and `web_fetch` give scripts an object; what a direct model call reads stays byte for byte.

**Architecture:** Pi Durable's own `structuredOutputSchema` / `structuredOutput` (pi-durable 1.12.0, the latest;
README "A result has three channels"). Each tool builds its value inside its own extension. No shared runtime code;
one test helper, `runtime-js/test/structured.mjs`.

**Rules for every shape:**
- Every success path returns `structuredOutput`; error results return none (a script gets a rejection with the text).
- `more`: another page can be asked for. `truncated`: the list was capped and cannot be paged. `cut`: one string was
  shortened.
- Times are ISO 8601; `id`, `title`, `path`, `url` mean the same everywhere; closed sets are enums.
- Flags are booleans: required on the result, absent or `true` on an item.
- Every list and string is capped, so no result nears the 4 MiB script reply limit. `grep`, `find`, `ls` and
  `web_fetch` count bytes and lines as Durable does, so the object holds what the text holds. `web_search`,
  `tinfoil_web_fetch` and `read_conversation` cap by characters, and Durable bounds the text by bytes and lines, so it
  may cut the text earlier than the object.
- What the text scrubs or redacts is scrubbed in the object.

## Tasks

- [x] Test helper `test/structured.mjs`: `checkStructured(tool, value)` compiles the schema as `harness/tool.js` does.
- [x] Past conversations: tests through `api.executeTool()` (shapes, paging flags, scrubbing, errors), then code.
  `search_conversations` has `truncated` (no paging) and `unsearched`; `read_conversation` has `more` and, per
  message, `startsBefore`, `continues`, `cut`.
- [x] `grep`, `find`, `ls`: `truncated` covers the limit, the output budget and a cut listing.
- [x] `schedule_list`: `{ schedules }`, `status` and `start` as enums.
- [x] `web_search` (a union tagged by `mode`), `tinfoil_web_fetch` (`pages`), `web_fetch` (`body`, `cut`).
- [x] `agent-docs/docs/codemode.md`: these resolve to objects, the three words, one example.
- [x] Check what a script that treats a result as a string gets; measure the system prompt's added text.
- [x] Focused tests, typecheck, `scripts/pr-checks.sh`.
