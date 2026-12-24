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

Split from Phase 8 (owner, 2026-12-17). Extensions register A2UI renderers for their custom transcript entries (model-visible and hidden, via Pi Durable submit input/write with an entry kind), custom messages, and tools (rendering a tool's call and result from extension JS, beyond today's static pidroid.toolViews). Inspiration: pi-coding-agent 1.10.0 docs/extensions.md 'Message and entry rendering', 'Custom rendering', registerToolRenderer; examples message-renderer.ts, entry-renderer.ts, built-in-tool-renderer.ts. Hard part: drawing them while the runtime is asleep and when a conversation is reopened. Builds on Phase 8's extension surfaces (pid-3q46). Also Pi's sendMessage/appendEntry equivalents for commands. Planning starts with a design ticket.

## Tool rendering direction (owner, 2026-12-24)

- A conversation stores only tool call data, not how it is rendered. The data is what must stay durable. Don't store rendered output or archive old views in the history.
- Extension code renders, and the current extension handles every data version it supports. A static view per schema version would be too verbose and limiting.
- This leaves room to vary rendering by environment (phone, TUI, locale) and to match the current component catalog.
- This changes spec §7.6 (`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`): no extension code runs to draw a row, and the view comes from the stamped extension version.

## Proposed, for the design ticket

- The extension puts its own version in `details` (e.g. `details.v`); the runtime needs no schema version concept. It stands for the shape of `args` too.
- The stamp needs only `ext`. Lookup ignores `ver`, so a version bump keeps old rows rendered. Today `viewFor` (`ui/lib/conversation/tool_view.dart`) requires an exact `ext`@`ver`, so deleting a version or bumping a built-in drops old rows to the generic row.
- The renderer copes with calls that have no version or no `details`: pending calls, failures the harness writes itself, and existing rows.
- Generic row when the extension is deleted or disabled, or its renderer declines, throws or takes too long.
- In-memory caching of rendered output is fine.

## Open question: templates returned at registration

Should an extension be able to return one component template per tool and schema version at registration, reused for every matching call, instead of being called per row?

- It avoids per-row calls, but is nearly today's static views generated in code: structure can't depend freely on the call's data. Check what the A2UI catalog's bindings, lists and functions can express.
- It could be an optional second form beside per-call rendering. Suggested: start with per-call rendering plus an in-memory cache, and add templates only if measurements show a need.
