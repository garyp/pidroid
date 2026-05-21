# Extension Custom UI — Problem Statement and Design Sketch

**Status:** Exploration. Not a spec; not approved for implementation. Captured to preserve context for a future design pass.

**Date:** 2026-05-21

## Problem statement

Extensions in PiDroid run inside a Web Worker. They can produce structured data (`pi.appendEntry`, `ctx.ui.sendMessage`, custom tool results), but they cannot define how that data is rendered in the chat UI. The visual representation of every custom message type that an extension emits is fixed at PiDroid build time — extensions can produce data of any shape, but if there's no built-in React renderer for that data's `customType`, all the user sees is a fallback placeholder.

This breaks a fundamental design promise of the extension system. In upstream `pi-coding-agent` (terminal mode), extensions ship their own rendering logic alongside their tool/command logic — they decide what their output looks like. PiDroid currently denies them that capability.

## Goals (eventual)

- Extensions can define how their custom messages appear in chat history
- Renderers can be interactive (clickable buttons, expandable sections, input fields)
- The mechanism is safe enough that extensions from untrusted sources can be installed without the user reading their source code
- The story works across the PiDroid stack (mobile WebView and desktop Tauri), and doesn't require platform-specific extension authoring

## Non-goals

- Pixel-perfect parity with upstream Pi TUI rendering (terminal aesthetics aren't the target)
- Letting extensions navigate or restructure the chat UI outside of their own message slots (out of scope for this surface)
- Real-time animations or 60fps custom canvas rendering (out of scope; if needed, do it as a tool that opens a full-screen overlay)

## Current state

### What's shipped

**Display side (Phase 8b, main thread):**
- `ChatEntry` discriminated union includes `{ id: string; kind: "custom"; type: string; data: unknown }` (`src/ui/MessageList.tsx`)
- `<CustomMessage type data />` component (`src/ui/renderers/CustomMessage.tsx`) — looks up a renderer in the registry and either calls it or renders a `[custom: {type}]` greyed-out fallback
- `src/ui/message-renderer-registry.ts` — module-level `Map<string, CustomRenderer>` with `registerMessageRenderer(type, fn)` and `getMessageRenderer(type)` helpers. `CustomRenderer = (data: unknown) => React.ReactNode`. Re-registration replaces (last-write-wins).
- MessageList's dispatch routes `kind: "custom"` entries to `<CustomMessage>` correctly

**Data side (post-fix for Gap 1, in progress):**
- Worker-side `pi.appendEntry(type, data)` will emit a new `PiRpcEvent` variant the main thread can consume
- ChatView pushes a `kind: "custom"` ChatEntry on receipt
- `<CustomMessage>` renders — falling back to `[custom: {type}]` because nothing populates the registry

### What's missing (Gap 2)

The path from worker-side `pi.registerMessageRenderer(type, fn)` calls (made by extensions at load time) to the main-thread registry. Extensions in the worker can call the upstream API but the registration only takes effect in worker memory — never crosses to the main thread.

Result: even after Gap 1 is fixed and custom entries reach the UI, **every one renders as the fallback**. The CustomMessage registry is dead infrastructure.

## How upstream Pi TUI does it (reference design)

In upstream `@earendil-works/pi-coding-agent` (terminal mode), the renderer model is:

```ts
// From dist/core/extensions/types.d.ts:
registerMessageRenderer<T = unknown>(
  customType: string,
  renderer: MessageRenderer<T>
): void;

export type MessageRenderer<T = unknown> = (
  message: CustomMessage<T>,
  options: MessageRenderOptions,   // e.g. { expanded: boolean }
  theme: Theme,                     // colour helpers: theme.fg("error", "...")
) => Component | undefined;
```

`Component` is defined in `@earendil-works/pi-tui`:

```ts
export interface Component {
  render(width: number): string[];           // returns lines of text
  handleInput?(data: string): void;          // keyboard input when focused
}
```

Extensions import composable primitives (`Box`, `Text`, etc.) from `@earendil-works/pi-tui` and assemble them into a `Component` that produces terminal output. Example from `examples/extensions/message-renderer.ts`:

```ts
pi.registerMessageRenderer("status-update", (message, { expanded }, theme) => {
  const details = message.details as { level: string; timestamp: number } | undefined;
  const level = details?.level ?? "info";
  const color = level === "error" ? "error" : level === "warn" ? "warning" : "success";
  const prefix = theme.fg(color, `[${level.toUpperCase()}]`);
  let text = `${prefix} ${message.content}`;
  if (expanded && details?.timestamp) {
    text += `\n  ${theme.fg("dim", new Date(details.timestamp).toLocaleTimeString())}`;
  }
  return new Text(text, 0, 0);
});
```

Two things to notice:
1. The renderer is a **plain function** that runs in the same JS process as the extension. It can close over module-level state, use any imports the extension has.
2. The return value is a **runtime object** (a `Component` instance) with methods. The host calls `.render(width)` repeatedly as the terminal redraws.

The terminal runtime (Pi TUI) and the extension code run in one process. Registration is local; invocation is local; everything is in-memory.

## Why direct porting doesn't work for PiDroid

PiDroid's process model is different:

- Extensions run in a **Web Worker** (`src/agent/worker.ts`).
- The UI runs on the **main thread** with React.
- They communicate via `postMessage` (typed Pi RPC).

A renderer function defined in the worker can't be called from the main thread:
- Functions don't cross postMessage (only structured-clonable data does).
- Closures, imports, and module-level state belong to the worker's JS realm.
- The main thread's React reconciler needs renderers callable synchronously during render.

So we can't move the function across the wire. We have to either move the data across and render on the main side, or move the rendering surface to where the function is.

## Design space

Six broad directions, with tradeoffs:

### A. Function serialization

Ship the renderer's source code from worker to main thread as a string; `new Function(...)` it on the main side.

- **Pros:** preserves the upstream API (extensions write a function).
- **Cons:** terrible security model (arbitrary code from extensions, evaluated on the main thread with no sandbox). Closures don't serialize cleanly. Extensions that import other modules to render are dead in the water. Probably non-starter for untrusted-extension use cases.

### B. JSON element-tree description

Renderer returns a JSON-serializable tree like `{type: "Box", children: [{type: "Text", text: "..."}]}`. Main thread interprets, mapping each node to a React component from a built-in palette.

- **Pros:** safe (no code crossing). Cross-thread trivial. Cross-platform identical.
- **Cons:** loses interactivity unless we add an event-protocol layer (`{onClick: "<extension-side-id>"}` → message back to worker). Dynamic re-rendering on data change requires polling or a "rerun the renderer" round-trip. The element vocabulary becomes a meta-API we have to design, document, and version.
- **Variant:** use an existing format like [Adaptive Cards](https://adaptivecards.io/) or [Markdown with directives](https://github.com/remark-attendant/remark-directive). Saves designing the schema; inherits its limits.

### C. Iframe sandbox

Allocate an iframe per custom entry; the extension renders React (or anything) inside it, isolated from the main page's origin.

- **Pros:** strong isolation. Extensions can use any UI library. Established browser feature.
- **Cons:** heavy DOM cost per entry. Each iframe is its own JS realm — extensions need to ship their renderer code as a bundle. Coordinating layout (heights, scroll, focus) across iframes is fiddly. Not great in a long chat history.

### D. Web Components / Custom Elements

Extensions register a tag name + element class; main thread instantiates `<my-tag data="...">`.

- **Pros:** standard, framework-agnostic.
- **Cons:** Custom Elements live in one JS realm too — would need to ship their JS to the main thread (same problem as A). Or use the iframe approach to host them (same as C).

### E. Built-in renderer library

PiDroid ships a fixed set of pre-built React renderers (`checklist`, `table`, `card`, `keyvalue`, `progress`, etc.). Extensions pick one by name + supply data. Conceptually similar to Adaptive Cards but with a much smaller, curated vocabulary.

- **Pros:** safe. Familiar pattern (think of CRM "card" templates). Renderers can be high-quality and mobile-friendly because PiDroid owns them.
- **Cons:** extensions can't innovate visually; they're constrained to the curated set. Adding a new renderer requires shipping a new PiDroid release. Hits the same wall as B for arbitrary use cases.

### F. Worker-rendered HTML strings

Extension returns sanitized HTML; main thread renders via `dangerouslySetInnerHTML` + DOMPurify.

- **Pros:** simple wire format. Extensions write whatever HTML they want.
- **Cons:** static only. No event handlers across the wire. Sanitization removes most interactivity. Style coordination with the rest of the chat is awkward. Easy to get wrong securely.

## Hybrid likely

The most plausible eventual answer is probably a combination:

- **Built-in library (E) as the default** — solves 80% of use cases with high-quality, mobile-friendly, accessible components
- **JSON element-tree (B) as the escape hatch** — for extensions that need to compose layouts beyond what the built-ins support, with a small event-protocol layer for clicks/input
- **Function serialization (A) explicitly off-limits** for untrusted extensions; potentially allowed for system extensions only, gated behind a "you wrote this code yourself" trust boundary

This mirrors how mobile platforms handle UI extensibility: a rich built-in component set, JSON-driven layouts as an escape hatch (think iOS WidgetKit's SwiftUI views encoded as data), full custom code only in tightly-scoped contexts.

## Direction to explore: server-driven UI / A2UI

A direction worth investigating before settling on the hybrid above: **server-driven UI (SDUI)**, with [A2UI](https://github.com/google-a2a/A2UI) (Google's open Agent-to-UI protocol) as one concrete instantiation. The general idea: the agent (or here, the extension) emits a declarative description of the UI it wants, and the client renders it. The pattern is well-explored in mobile (Airbnb's Ghost Platform, Lyft's SDUI, Spotify's HubFramework, Meta's Bloks) and has natural alignment with the "extension produces structured data, client renders" shape we're already heading toward.

Key questions to answer for PiDroid:
- **A2UI specifically vs. SDUI generally** — is the A2UI schema the right vocabulary, or do we want a smaller PiDroid-specific one inspired by it? A2UI is designed for agent-to-UI, which is conceptually adjacent but not identical to extension-to-UI.
- **Component palette** — what's the right set of primitives? A2UI defines text/buttons/cards/forms; we'd want primitives that compose with PiDroid's existing theme tokens and mobile constraints.
- **Interactivity model** — A2UI has structured event/action handlers. How does that map onto extension callbacks in the worker (the click is on the main thread; the handler lives in the worker; bridge via Pi RPC).
- **Streaming / dynamic updates** — A2UI supports patches/updates to in-flight UI. Does PiDroid need that, or is "re-emit the whole tree" sufficient for chat-history-anchored entries?
- **Adoption path** — could we adopt A2UI's schema *as* PiDroid's JSON element-tree DSL (option B above)? That would give us shared tooling, shared mental model with other agent platforms, and a potential migration path for extensions written against the standard.

This sits between options B (JSON element-tree) and E (built-in library) in the design space — it's option B with a curated, well-thought-out vocabulary that already has industry traction. Worth a focused exploration session before designing PiDroid's own DSL from scratch.

## Open questions

1. **What's the right vocabulary** for the built-in renderer library? Inspired by upstream Pi TUI's components (`Box`, `Text`)? By Material Design? By terminal aesthetics matching PiDroid's existing theme tokens?

2. **Interactivity protocol.** If a checklist item has a checkbox, the user's tap needs to reach the extension. Round-trip via Pi RPC? Synthetic event with an extension-side handler id? What's the latency profile?

3. **Dynamic re-rendering.** If the data underlying a custom entry changes (e.g., the agent toggles a todo, the count badge needs updating), how does the main thread know? Push from worker via new event? Re-mount on every change? Diff the rendered output?

4. **System extensions vs user extensions.** Should the trust boundary be different? PiDroid ships its own extensions (`permission-gate`, `mobile-defaults`, etc.) — for those, the function-serialization risk is moot. Future user-installed extensions are different.

5. **Compatibility with upstream `MessageRenderer` API.** Can extensions written for terminal-mode Pi work on PiDroid unchanged, or do they need a PiDroid-specific adapter? Ideal: same `registerMessageRenderer` signature, but the renderer's return value is interpreted differently per platform.

6. **Streaming custom entries.** Today's `appendEntry` is atomic. Should custom entries support delta updates the way assistant messages do? Important for long-running tool output, less so for one-shot displays.

7. **Persistence.** The CustomMessage data is in the session JSONL, so it survives reloads. But the renderer registration is in memory — on reload, the extension re-runs and re-registers. Is there a window where loaded custom entries exist with no registered renderer? (Fallback handles this — but worth confirming the UX.)

## Recommended next step

Before designing the wire protocol or building anything: build **one** built-in PiDroid renderer for a known use case — e.g., a `checklist` renderer that the `todo` extension uses. This lets us:

- Validate the registry's invocation flow on real data
- Prototype the React renderer style that matches the existing theme tokens
- Discover the missing pieces (interactivity? streaming? state management?) by building one real example end-to-end
- Defer the cross-thread extension-shipped renderer question until we know what good renderers actually need to do

If the `checklist` renderer ships well, we'll have a much better sense of whether option E alone is sufficient, or whether B or some hybrid is genuinely needed.

## Suggested follow-up tasks

- **Now:** ship Gap 1 (worker → main thread data flow for `appendEntry`) — in progress.
- **Soon (this gives us evidence for the design):** add a built-in `todo_list` renderer in PiDroid that the `todo` extension's data can be passed to (the extension stops trying to register its own renderer; PiDroid recognizes the `customType` and uses its built-in). This is option E for one use case.
- **Later (real design pass):** evaluate the built-in renderer for usability. Decide whether to extend the built-in library, expose the JSON element-tree DSL (option B), or both.
- **Eventually:** if user-installed extensions become a real product surface, revisit the trust boundary. Function-serialization (A) for system extensions might be a reasonable compromise even if it's off-limits for user-installed ones.
