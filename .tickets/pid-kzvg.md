---
id: pid-kzvg
status: open
deps: []
links: []
created: 2026-12-26T08:47:37Z
type: bug
priority: 3
tags: [review, core, android]
---
# Sign-in edge cases: background timeout, cancelled sign-in, DPoP, broken metadata

Cut from docs/release/known-limits.md (owner, 2026-12-26). (1) Android stops the sign-in helper after about three minutes in the background. (2) A sign-in cancelled at the last moment can leave a key or grant at the provider. (3) MCP servers that require DPoP show 'Not reachable'. (4) Unreadable sign-in metadata fails with 'the sign-in service's details are not valid'.

