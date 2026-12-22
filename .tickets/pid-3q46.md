---
id: pid-3q46
status: closed
deps: [pid-xefg, pid-0bg8]
links: []
created: 2026-12-07T00:00:00Z
type: epic
priority: 1
tags: [phase-8]
---
# Phase 8: Extension surfaces and UI slots

Extensions send their own A2UI surfaces, taps on them go to the extension, and extensions fill named UI slots in the app. First slot: the conversation's status line (model, context used, etc.), shipped as a built-in extension that a third-party one can replace. One phase because both halves need extension-owned surfaces and an `onAction` tap path (owner, 2026-12-07, v2 list). Planning starts with the design ticket (pid-dk3l); plan tasks become children of this epic. The phase moved up to just after Phase 7 and the trusted/untrusted split came after it (owner, 2026-12-12).

Design inputs, all to be checked against the latest upstream first:

**Extension-owned surfaces and tap handlers** (owner, 2026-12-03)
- Extensions send A2UI themselves through the same path as `render_ui`: same catalog, validation, caps, history rebuild and Home pins. Extensions trust each other, as everything in the JS runtime already does (spec L335, docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md).
- A surface sent from an extension's own tool call sits in the timeline like the agent's. One sent outside a tool call needs a transcript entry to anchor it (e.g. a Pi custom message).
- New: taps on an extension's surface go to an `onAction` handler on that extension instead of a model turn (v1's Widget `onAction`). The handler must be replay-safe under Pi Durable and run when the runtime wakes, because the runtime may be suspended when the tap arrives.

**Extension UI slots** (owner, 2026-12-03)
- Pi (not Pi Durable) gives extensions `ctx.ui.setStatus`, `setWidget(key, ..., {placement})`, `setFooter` (with a footer data feed: model, context usage), `setHeader`, `setWorkingMessage`, `setTitle` and the `select`/`confirm`/`input` dialogs (pi-coding-agent 1.8.0 `dist/core/extensions/types.d.ts` L89-135). Inspiration, not a contract; PiDroid's API need not match.
- v1 did this: `origin/main` `src/agent/widgets/slot-runtime.ts` (`SlotRuntime.setSlot(slot, key, factory)`, overlay with a `done(result)` callback, per-slot `onAction`), slots `header | footer | above-chat | above-input | overlay | sidebar` (`src/pi-rpc/types.ts` L307); design and plan `docs/superpowers/plans/2026-06-02-extension-ui-a2ui-phase-6.md` (v1 branch).
- Shape for v2: named slots in the Flutter app (status line, above/below the composer, the working row, the conversation header; later the surface pane and a Settings section), each holding one A2UI surface per extension key, through the same catalog, validation and caps as chat surfaces. Taps go to the extension's `onAction`. Extensions get read-only conversation data (model, context usage) to fill the status line.
- To design: several extensions in one slot (side by side as Pi's `setStatus` does, or last-wins with a Settings choice); update batching (context usage changes per token); Rust keeps each slot's last surface so it shows while the JS runtime is suspended, as with Home pins; a per-slot height limit.

**Related tickets:** the unplaced A2UI features (tag `a2ui`: pid-8z7s, pid-s9q7, pid-2l6x, pid-lsyg) are linked from the design ticket, which decides which join. Phase 7 follow-ups suggested for this phase: pid-gykd, pid-z0h7, pid-vx3n.

## Notes

**2026-12-19T15:28:40Z**

Implemented on claude/happy-fermi-ksbejv; PR #148. Deferred work is in the tickets that depend on this epic.
