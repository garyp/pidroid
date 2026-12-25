---
id: pid-gndu
status: closed
deps: []
links: [pid-0g0f]
created: 2026-12-18T10:02:39Z
type: bug
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, security]
---
# Tinfoil: a search grant also covers tinfoil_web_fetch

Grants are keyed by verb and path, not tool (broker/grants.rs Grant::applies_to). web_search and tinfoil_web_fetch both declare POST https://websearch.tinfoil.sh/mcp, so Allow Always / 1 hour / this conversation given on a search card also lets fetches go out unasked (test: an_always_grant_for_a_search_covers_a_fetch in core/pidroid-core/tests/tinfoil_web_tools.rs). A fetch is a stronger exfiltration channel than a search (the URLs are sent, though the card shows them in full). Options: give fetch a distinct request (needs a distinct URL, e.g. a query the server ignores, to verify live with a real key), or a per-tool grant key, or make the fetch card Once-only.

## Acceptance Criteria

A grant given for a search does not cover a fetch, tested; or the owner decides it is acceptable and the test records it.


## Notes

**2026-12-18T12:53:39Z**

Owner (2026-12-18): a per-tool grant key is fine if easy; it is not (Grant has no tool field: policy schema, broker matching and the Settings grant UI all change), so this stays a known issue for now.

**2026-12-25T10:12:46Z**

2026-12-25: fixed by pid-0g0f (fetch declares its own always-ask request; no per-tool grant key needed). Close this as a duplicate when pid-0g0f closes.

**2026-12-25T11:21:54Z**

2026-12-25: covered by pid-0g0f (closed): tinfoil_web_fetch declares its own always-ask request, so no search grant covers it; test a_search_grant_never_covers_a_fetch in core/pidroid-core/tests/tinfoil_web_tools.rs. Closing as a duplicate.
