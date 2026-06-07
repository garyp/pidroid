# Displaying UI in a conversation

This guide is about answering the user with **interactive UI** during a
conversation — a choice list instead of "reply with 1, 2, or 3", a form to
collect structured input, a progress card for a long job, a confirmation card
before a destructive step — rather than (or alongside) a plain-text reply.

Read this if you are *deciding how to respond to the user*. If you are building
an extension, start with
[Displaying UI from an extension](extension-ui.md) instead; this guide builds on
the same mechanism.

## Table of contents

- [What's possible today](#whats-possible-today)
- [The supported pattern: a tool that renders UI](#the-supported-pattern-a-tool-that-renders-ui)
- [Worked example](#worked-example)
- [Collecting input back from the user](#collecting-input-back-from-the-user)
- [When to use UI vs. text](#when-to-use-ui-vs-text)
- [Current limitations](#current-limitations)

## What's possible today

Read this part carefully — it is the crux.

PiDroid has a **complete rendering pipeline** for interactive in-chat UI
(surfaces, the [component catalog](reference.md#component-catalog), data binding,
action routing, persistence). What it does **not** have is a way for *you, the
LLM,* to emit a surface directly. Concretely:

- A surface is created when **worker-side extension code** calls
  `pi.sendMessage({ customType, display: true })` against a registered renderer
  (see [extension-ui.md](extension-ui.md#in-chat-surfaces)).
- Your assistant turns produce **text and tool calls** — not custom messages.
  There is no built-in tool that takes a UI description and renders it, and your
  text output is never interpreted as components.

So the **only** way you can put interactive UI into the conversation today is
**indirectly, through a tool**: an extension registers a tool with
`pi.registerTool(...)`; when you call that tool, its handler (extension code)
calls `pi.sendMessage(...)` to render the surface. The surface then appears
inline as the result of your tool call.

> **Does PiDroid have what it needs for this right now?** The rendering half:
> yes, fully. The agent-facing half: **only if an extension provides a
> UI-rendering tool.** There is no general-purpose, always-available "render UI"
> tool shipped today, so out of the box you cannot produce interactive UI in a
> fresh session. A first-class agent-facing mechanism is proposed in the design
> spec — see [Current limitations](#current-limitations).

## The supported pattern: a tool that renders UI

The bridge from "LLM wants to show UI" to "a surface appears" is a custom tool.
The extension author writes it once; you invoke it like any other tool.

```
You (LLM)  ──calls──▶  custom tool (pi.registerTool)
                            │  handler runs in the worker
                            ▼
                       pi.sendMessage({ customType, display: true, details })
                            │
                            ▼
                       registered renderer builds a Surface  ──RPC──▶  rendered inline
```

Two halves an extension must provide:

1. **A renderer** for a `customType` (`pi.registerMessageRenderer`) that turns the
   tool's payload into a [widget](extension-ui.md#writing-a-widget).
2. **A tool** (`pi.registerTool`) whose `execute` validates the model-supplied
   arguments and calls `pi.sendMessage` with that `customType` and `details`.

From your side, you just call the tool with structured arguments. The tool's
schema is what constrains what you can render — you supply *data*, the extension
supplies the *components*.

## Worked example

An extension that gives you a `present_choices` tool which renders a tappable
list and reports the user's pick back to the conversation:

```typescript
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";
import { Column, Text, Button } from "@pidroid/widgets";
import type { Surface, Widget, CustomMessageLite } from "@pidroid/widgets";

interface ChoicesExt {
  registerMessageRenderer(t: string, f: (m: CustomMessageLite, s: Surface) => Widget): void;
  registerTool(def: unknown): void;
  sendMessage(m: { customType: string; content: string; display: boolean; details?: unknown }): void;
  sendUserMessage(text: string, opts?: { deliverAs?: "steer" | "followUp" }): void;
}

export function presentChoices(pi: ExtensionAPI): void {
  const piX = pi as unknown as ChoicesExt;

  // 1. Renderer: build a button per choice; on tap, feed the pick back to the LLM.
  piX.registerMessageRenderer("choices", (message, _surface) => {
    const { question, options } = message.details as { question: string; options: string[] };
    return {
      render(surface: Surface) {
        surface.create(
          Column({
            children: [
              Text(question, { variant: "h4" }),
              ...options.map((opt, i) => Button({
                child: Text(opt),
                action: { event: { name: "pick", context: { index: i } } },
              })),
            ],
          }),
          {},
        );
      },
      onAction(action) {
        if (action.name === "pick") {
          const choice = options[(action.context as { index: number }).index];
          // Tell the LLM what the user chose so the conversation can continue.
          piX.sendUserMessage(`I chose: ${choice}`, { deliverAs: "followUp" });
        }
      },
    } satisfies Widget;
  });

  // 2. Tool: callable by the LLM. Its handler renders the surface.
  piX.registerTool({
    name: "present_choices",
    label: "Present choices",
    description: "Ask the user to pick one option from a list using a tap UI.",
    promptGuidelines: [
      "Use present_choices when offering the user a small set of mutually exclusive options.",
    ],
    parameters: Type.Object({
      question: Type.String(),
      options: Type.Array(Type.String()),
    }),
    async execute(_id: string, params: { question: string; options: string[] }) {
      piX.sendMessage({
        customType: "choices",
        content: `Asked: ${params.question} (${params.options.join(", ")})`,
        display: true,
        details: params,
      });
      return { content: [{ type: "text", text: "Presented choices to the user." }] };
    },
  });
}
```

With that extension loaded, you produce interactive UI simply by calling the
`present_choices` tool. The component vocabulary you can reach is whatever the
tool's renderer composes — here, a question and a column of buttons.

## Collecting input back from the user

A surface is a side display; it does not, by itself, resume the conversation.
When the user interacts (taps a button, submits a form), the widget's `onAction`
runs in the worker and must explicitly route the result back into the turn loop:

- **`pi.sendUserMessage(text, { deliverAs })`** — inject the user's choice as if
  they typed it, so your next turn sees it (used above). `deliverAs: "followUp"`
  waits until you're idle; `"steer"` interrupts after the current tool batch.
- **`pi.sendMessage({ customType, display: false, content })`** — record a
  non-visible note the LLM will see (e.g. a state snapshot), without a new chat
  bubble.

Pick `sendUserMessage` when the interaction should drive your next response;
pick a `display:false` `sendMessage` when it should just update context. See
[reference → Persistence and reload](reference.md#persistence-and-reload).

## When to use UI vs. text

Reach for an interactive surface when it genuinely beats text:

- **A bounded choice** → a tap list (`present_choices`-style) instead of "reply
  with a number".
- **Structured input** → a [form](reference.md#prebuilt-widgets) (name + toggles
  + date) instead of a back-and-forth interrogation.
- **A confirmation before a risky action** → a confirm card, or just the native
  [`ctx.ui.confirm`](extension-ui.md#native-dialogs) dialog.
- **Live progress** of a long task → a [progress](reference.md#prebuilt-widgets)
  surface that advances in place.

Prefer plain text when the answer is explanatory, open-ended, or you have no tool
that renders the UI you'd want. Don't describe a UI in prose as if it were
rendered — if no UI tool is available, just answer in text.

## Current limitations

These are real today; don't work around them silently — surface them to the user
or the maintainer when relevant.

1. **No direct LLM → surface path.** You can only render UI by calling a
   tool an extension registered. With no such extension/tool loaded, interactive
   in-chat UI is not available to you in that session.
2. **No general-purpose built-in UI tool ships by default.** Each capability
   (choices, forms, cards) currently needs a bespoke tool + renderer in an
   extension. A first-class agent-facing mechanism — e.g. a built-in
   `display_ui` tool that renders a validated, catalog-constrained tree, or a
   small built-in "interactive UI" extension exposing choice/form/card tools — is
   specified in
   [`docs/superpowers/specs/2026-06-07-a2ui-agent-docs-and-delivery-design.md`](../../superpowers/specs/2026-06-07-a2ui-agent-docs-and-delivery-design.md)
   but **not yet implemented**.
3. **Surfaces aren't in the transcript.** What the LLM sees is the `content`
   string you (or the tool) pass to `sendMessage`, never the rendered
   components. Always pass a faithful text `content` so the conversation record
   stays meaningful.

For the components, builders, and protocol behind all of this, see the
[UI component reference](reference.md).
