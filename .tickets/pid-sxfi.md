---
id: pid-sxfi
status: closed
deps: []
links: [pid-qeor]
created: 2026-12-30T15:21:37Z
type: feature
priority: 3
tags: [ux, ui, runtime-js, owner-observations]
---
# Reach the matching messages of a conversation that a search found by its title

A conversation whose title holds the search's words is listed under In titles (or Archived) without an excerpt or a 'more matches' line, so its matching messages can't be reached from search. A title is often the first message, so this is common. pid-qeor added the line only under results found by message text (ui/lib/conversation/conversation_list_page.dart, runtime-js/src/pidroid/conversations.ts searchMessages drops title matches). Needs a product decision on what such a row shows.

## Acceptance Criteria

The user can reach the matching messages of a title-matched result, or the product manager decides it need not.


## Notes

**2026-12-30T16:40:50Z**

Done (product manager's call): a title match whose messages match has a line 'N matches in messages' that opens to all of them, under Archived too. The count shares pid-qeor's budgets; counting has its own small budget (COUNT_BUDGET_CHARS), and where it stops before reaching a match the line says 'Look for matches in messages'. Message counting covers at most 50 title matches.
