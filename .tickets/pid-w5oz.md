---
id: pid-w5oz
status: in_progress
deps: []
links: []
created: 2026-12-30T07:04:58Z
type: bug
priority: 2
tags: [core, release-2-7]
---
# Bound an MCP server's tool list across all its pages

A server's tools are all kept, with no count cap. Each tools/list page is bounded at 4 MiB, but pi-mcp follows nextCursor for up to 1,000 pages and holds every tool, and PiDroid then registers each one and keeps a record of it in the core (McpState observed), so a hostile or broken server can run the app out of memory. Bound the whole list on a memory measure (owner decision 40) and say on the server page when it is passed.

## Acceptance Criteria

A list of many maximum-size pages is refused with a message, and the app keeps running.


## Notes

**2026-12-31T00:58:16Z**

pid-bqtr re-review (2026-12-31): #451 removed 2.5.0's 256-tools-per-server cap in the core before this bound exists. No release tag; 2.6.0 ships without a bound unless this is taken.

**2026-12-31T01:05:09Z**

2026-12-31, product manager: 2.7.0, first among its P2s. 2.6.0 ships without the bound: it takes a hostile or broken server that the user added themselves, and the result is the app stopping, not lost data. Not a known-limits entry. If a server is ever seen to do this, it moves up.
