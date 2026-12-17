---
id: pid-la9h
status: open
deps: []
links: [pid-jlkp]
created: 2026-12-17T12:35:41Z
type: feature
priority: 3
tags: [ext-providers, tinfoil]
---
# Turn an extension's tools on or off from its provider settings

Owner request 2026-12-17: toggle the Tinfoil web search tools on or off in the provider's settings page. Today the only switch is the whole extension (Settings -> Extensions); MCP servers have per-tool handling (mcp_servers_page.dart) but extension tools have no per-tool switch. Find what exists for tools of an installed extension and whether a per-tool disable can be a Rust-owned setting that the runtime reads when it builds the tool list; if it needs a lot of new plumbing, say so here instead of building it.

## Acceptance Criteria

A user can turn the web search tools off without disabling the extension, and the model no longer sees them; or the ticket records why that needs too much new plumbing.

