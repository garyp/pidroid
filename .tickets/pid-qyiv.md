---
id: pid-qyiv
status: open
deps: [pid-3q46]
links: []
created: 2026-12-18T14:17:59Z
type: epic
priority: 2
tags: [phase-8b]
---
# Phase 8b: Renderers for custom entries, messages and tools

Split from Phase 8 (owner, 2026-12-17). Extensions register A2UI renderers for their custom transcript entries (model-visible and hidden, via Pi Durable submit input/write with an entry kind), custom messages, and tools (rendering a tool's call and result from extension JS, beyond today's static pidroid.toolViews). Inspiration: pi-coding-agent 1.10.0 docs/extensions.md 'Message and entry rendering', 'Custom rendering', registerToolRenderer; examples message-renderer.ts, entry-renderer.ts, built-in-tool-renderer.ts. Hard part: drawing them while the runtime is asleep and when a conversation is reopened; likely render once and store the result, as chat surfaces do. Builds on Phase 8's extension surfaces (pid-3q46). Also Pi's sendMessage/appendEntry equivalents for commands. Planning starts with a design ticket.

