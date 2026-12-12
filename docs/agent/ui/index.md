# Displaying UI in PiDroid

PiDroid can show **rich, interactive UI** — buttons, forms, checklists, progress
bars, cards, images, and out-of-chat panels — instead of plain text. There are
two situations where this matters, and they have separate entry points:

- **You are writing a PiDroid extension** and want it to present UI rather than
  print text. → [Displaying UI from an extension](extension-ui.md)
- **You are in a conversation with the user** and want to answer with an
  interactive surface instead of (or alongside) a text reply. →
  [Displaying UI in a conversation](in-chat-ui.md)

Both routes draw the same components from the same vocabulary. The shared
component catalog, the declarative tree builders, data binding, and the surface
protocol are documented once in the
[UI component reference](reference.md); the two guides above link into it rather
than repeating it.

> **The mechanism, in one line.** UI is described declaratively in the agent
> worker as a tree of catalog components; only that JSON-serialized description
> crosses to the main thread, where a fixed renderer draws it. No rendering code
> ever leaves the worker. The protocol underneath is
> [A2UI](https://a2ui.org) (Google's open Agent-to-UI protocol); you rarely
> touch it directly — the [tree builders](reference.md#tree-builders) and the
> [prebuilt widgets](reference.md#prebuilt-widgets) sit on top of it.

## Which guide do I need?

| You want to… | Read |
|---|---|
| Render an interactive surface inline in the chat history from an extension | [extension-ui.md → In-chat surfaces](extension-ui.md#in-chat-surfaces) |
| Put a panel outside the chat (header, footer, sidebar, above the input) | [extension-ui.md → Out-of-chat slots](extension-ui.md#out-of-chat-slots) |
| Pop a modal overlay that returns a value | [extension-ui.md → Overlays](extension-ui.md#overlays) |
| Reuse a checklist / progress / form / card without building a tree | [reference.md → Prebuilt widgets](reference.md#prebuilt-widgets) |
| Build your own reusable widget | [extension-ui.md → Writing a widget](extension-ui.md#writing-a-widget) |
| Drop down to the raw component tree or surface protocol | [reference.md → Tree builders](reference.md#tree-builders), [reference.md → The surface protocol](reference.md#the-surface-protocol) |
| Answer the user mid-conversation with interactive UI | [in-chat-ui.md](in-chat-ui.md) |
| Port an upstream Pi extension / check what `ctx.ui` & TUI APIs work here | [upstream-compat.md](upstream-compat.md) |

## The model in 30 seconds

- A **surface** is one rendered region (an inline chat entry, a slot panel, or an
  overlay). It has a JSON **data model** and a **component tree**.
- A **component** is a catalog primitive the renderer knows how to draw (`Text`,
  `Row`, `Button`, `CheckBox`, …). You reference components by name; you never
  ship their implementation.
- A **widget** is worker-side code that *builds* a component tree and reacts to
  user actions. Prebuilt widgets live in
  [`@pidroid/widgets`](reference.md#prebuilt-widgets); you can also write your
  own.
- Component properties **bind** to paths in the data model
  (`bind("/count")`). Patch the data model and only the bound components
  re-render — that is what makes incremental updates (a progress bar advancing,
  a checkbox toggling) cheap.
- The user interacting with a surface sends an **action** back to your widget's
  `onAction(action)`; the widget responds by patching the surface.

See the [reference](reference.md) for the full catalog and API.

## Important constraints

- **The catalog is fixed.** You can only compose UI from the
  [components the renderer ships](reference.md#component-catalog). You cannot add
  a new component type from an extension — that keeps untrusted extensions safe
  and the frontend portable. Compose richer UI from existing components, or wrap
  the pattern in a [widget](extension-ui.md#writing-a-widget).
- **Surface updates are not conversation history.** Drawing or updating a surface
  is invisible to the LLM and is *not* written to the session. Only an explicit
  [`pi.sendMessage()`](reference.md#persistence-and-reload) records anything the
  LLM (and a reload) will see.
- **The agent (LLM) cannot emit a surface directly.** Today the LLM can only
  *trigger* UI through a tool an extension registers. See
  [in-chat-ui.md](in-chat-ui.md) for what works now and what is still missing.
