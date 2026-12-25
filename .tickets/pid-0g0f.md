---
id: pid-0g0f
status: in_progress
deps: []
links: [pid-tfxo]
created: 2026-12-25T09:20:45Z
type: bug
priority: 1
parent: pid-0bg8
tags: [security, ext-providers, tinfoil]
---
# A lasting web_search grant also lets tinfoil_web_fetch read any page unasked

web_search and tinfoil_web_fetch (runtime-js/src/builtins/tinfoil/websearch.ts) declare the same request, POST websearch.tinfoil.sh/mcp, and standing grants are keyed by verb and path, so Allow for 1 hour, This conversation or Always on a search card also covers every later fetch of any URL. core/pidroid-core/tests/tinfoil_web_tools.rs an_always_grant_for_a_search_covers_a_fetch pins it. The user sees a search card, and the fetch tool's description says they are asked before each fetch. Risk: instructions injected into search results could get the agent to fetch a URL carrying private data, with no card. Once is not affected. Seen on the owner's phone with 2.1.0 (2026-12-25).

## Acceptance Criteria

A grant given for a search does not cover a fetch: fetch declares its own request (decide whether per target site, as web_fetch does, or ask every time), with a test, and the tool description matches.

