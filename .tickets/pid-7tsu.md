---
id: pid-7tsu
status: in_progress
deps: [pid-40lr]
links: [pid-0pui]
created: 2026-12-26T08:26:28Z
type: bug
priority: 3
parent: pid-2jly
tags: [runtime-js, ux, conversation-and-approvals]
---
# Tell the model the truth about when the user is asked for a Tinfoil search

The text the model reads for Tinfoil's tools says the user is asked every time: 'The user is asked before each search' (web_search description, runtime-js/src/builtins/tinfoil/websearch.ts) and 'Each use asks the user first' (runtime-js/src/builtins/tinfoil/create.ts). That is not true once the user has given a lasting Allow, so the model can tell the user they will be asked when they will not, or hold back a search it thinks will interrupt them. The page fetch description already says 'unless they have allowed page fetches for good'; make the search text match, and check status.ts for the same claim. Found while answering the owner's review of the 2.2.0 release notes (2026-12-26). Wording only; the owner's decision on whether answer mode may open pages is tracked separately.

## Acceptance Criteria

No Tinfoil tool text says the user is always asked; each says the user is asked unless they have allowed it, with a test on the description text.


## Notes

**2026-12-26T18:16:58Z**

Release note: none needed on its own (wording only, covered by pid-0pui's). Done: web_search, tinfoil_web_fetch, tinfoil_status and the prompt section say the user is asked unless they have allowed it; tinfoil_tool_texts_say_the_user_is_asked_unless_they_have_allowed_it (runtime-js/test/tinfoil.test.mjs) checks it.
