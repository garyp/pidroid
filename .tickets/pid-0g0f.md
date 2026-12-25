---
id: pid-0g0f
status: closed
deps: []
links: [pid-tfxo, pid-gndu, pid-tv97]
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


## Notes

**2026-12-25T10:12:46Z**

2026-12-25: implemented on claude/project-thread-26aauc: every tinfoil_web_fetch call declares its own request (always_ask, with the pages), and answer-mode search opens no page. Release note (for the PR and release notes, not docs/CHANGELOG.md): "Tinfoil page fetches now ask each time. A permission given for web search no longer covers them." The journey web_search_asks_first is extended but not yet run on an emulator (plan Task 5 step 2); close after it passes. Lasting grants made on a 2.1.0 fetch card are POST /mcp grants: they stay and cover search only.

**2026-12-25T10:47:18Z**

2026-12-25 (code review): tinfoil_web_fetch was replay "safe", so a rerun after process death skipped the gate and its POST /mcp could go out on a lasting search grant with no card. Now replay "unsafe" (test a_fetch_cut_off_by_a_restart_is_not_run_again).

**2026-12-25T11:20:07Z**

2026-12-25: web_search_asks_first passed on a run.cloud emulator (x86_64, mock model; set_key_boots + the journey, 2/2): a search allowed Always, then a fetch still asked, showing both addresses, with only Allow once and Deny (the Always chip is for Deny alone). What needs a real Tinfoil key is in pid-tfxo.
