---
id: pid-ck42
status: open
deps: []
links: []
created: 2026-12-26T08:47:37Z
type: bug
priority: 3
tags: [review, core, ui]
---
# Anytype and approval-card small gaps

Cut from docs/release/known-limits.md (owner, 2026-12-26). (1) After an Anytype sign-out, another app that takes the port can receive one request with the Anytype key (needs a change in Anytype). (2) A local-network MCP server whose name resolves to the phone can reach Anytype's port, without the key. (3) A card for an Anytype object found earlier shows only its number, not its title. (4) While reconnecting, the agent can be told an Anytype tool does not exist. (5) A lasting Deny on a Tinfoil page fetch card also blocks Tinfoil search. (6) A second credential in a provider request under an unknown header or query name is not refused.

