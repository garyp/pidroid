---
id: pid-gkc0
status: open
deps: []
links: []
created: 2026-12-30T06:00:54Z
type: task
priority: 3
tags: [ui]
---
# Build the MCP tool list and the slash sheet lazily

Neither has a count cap (pid-c4ex), and both build every row at once: McpServerDetails (ui/lib/settings/mcp_servers_page.dart) puts each tool in a Column, and _SlashSheet (ui/lib/composer.dart) puts each command, prompt and skill in a Column inside its ListView. With hundreds or thousands of rows, opening the page or the sheet is slow. Source: docs/superpowers/plans/2026-12-30-pid-c4ex.md, T11.

