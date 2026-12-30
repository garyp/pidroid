---
id: pid-sxfi
status: open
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

