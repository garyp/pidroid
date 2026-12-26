---
id: pid-saob
status: open
deps: []
links: []
created: 2026-12-26T08:47:37Z
type: bug
priority: 3
tags: [review, core, ui]
---
# MCP server page and connection gaps

Found listed in docs/release/known-limits.md before it was cut to major limits (owner, 2026-12-26). (1) The MCP server page shows only the first 256 characters of a tool's title and description, and no arguments, while 'Allow read-only tools without asking' pins all of what the server sent. (2) After PiDroid turns that setting off because tools or instructions changed, the page does not show what changed. (3) A server that redirects /mcp to /mcp/ (some Python servers) connects only after its site is allowed, and the read-only setting cannot be turned on for it.

