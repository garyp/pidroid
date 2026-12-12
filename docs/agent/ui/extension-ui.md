# Displaying UI from an extension

A PiDroid extension can present interactive UI instead of plain text: an inline
surface in the chat history, a panel docked outside the chat, or a modal overlay
that returns a value. This guide covers all three, plus how to use the prebuilt
widgets and how to write your own. For the component catalog, the tree builders,
data binding, and the surface protocol, see the
[UI component reference](reference.md).

This guide assumes you already know how to write a PiDroid extension (a
TypeScript module that receives `pi: ExtensionAPI`). If not, read the upstream
[extensions doc](../../../node_modules/@earendil-works/pi-coding-agent/docs/extensions.md)
first — PiDroid extensions are upstream Pi extensions with a few PiDroid-specific
additions (`pi.registerMessageRenderer`, `pi.ui`, and the `ctx.ui` surface
methods) documented here.

## Table of contents

- [The two placements](#the-two-placements)
- [In-chat surfaces](#in-chat-surfaces)
- [Out-of-chat slots](#out-of-chat-slots)
- [Overlays](#overlays)
- [Using prebuilt widgets](#using-prebuilt-widgets)
- [Writing a widget](#writing-a-widget)
- [Going lower level](#going-lower-level)
- [Native dialogs](#native-dialogs)
- [Imports and the two `ui` namespaces](#imports-and-the-two-ui-namespaces)

## The two placements

| Placement | Lives | Created by | Survives reload? |
|---|---|---|---|
| **In-chat surface** | Inline in the conversation, at the point it was created | `pi.registerMessageRenderer` + `pi.sendMessage({ customType })` | Yes — anchored to a session message; rebuilt from history |
| **Out-of-chat slot** | A named region outside the chat (header, footer, sidebar, above input/chat) | `ctx.ui.setWidget` / `setHeader` / `setFooter` | No — transient; re-create on `session_start` if needed |
| **Overlay** | A floating modal over everything | `ctx.ui.custom(...)` | No — transient; resolves a value then closes |

In-chat surfaces are the right choice when the UI *is* a turn in the
conversation (a checklist the run produced, a result card). Slots are for
persistent ambient UI (a status panel). Overlays are for a one-shot question
that returns an answer.

## In-chat surfaces

An in-chat surface is two steps: **register a renderer** for a `customType`, then
**send a custom message** of that type. The renderer runs in the worker, builds
the UI, and returns a [widget](#writing-a-widget) that handles interactions.

```typescript
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { ProgressWidget } from "@pidroid/widgets";
import type { Surface, CustomMessageLite, Widget } from "@pidroid/widgets";

// PiDroid adds a 2-arg registerMessageRenderer; cast through unknown so it does
// not collide with upstream's 3-arg TUI MessageRenderer<T> signature.
interface PiDroidExt {
  registerMessageRenderer(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => Widget,
  ): void;
  registerCommand(
    name: string,
    def: { description: string; handler: (args: unknown, ctx: unknown) => Promise<void> },
  ): void;
  sendMessage(message: {
    customType: string;
    content: string;
    display: boolean;
    details?: unknown;
  }): void;
}

export function myExtension(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidExt;

  // 1. Register a renderer keyed by customType. It runs once per matching
  //    display:true message and returns a widget bound to that surface.
  piX.registerMessageRenderer("progress", (_message, _surface) => {
    return new ProgressWidget({ title: "Processing", iconName: "hourglass_empty" });
  });

  // 2. Emit a custom message of that type to make the surface appear in chat.
  piX.registerCommand("go", {
    description: "Start a job with a live progress bar",
    handler: async () => {
      piX.sendMessage({ customType: "progress", content: "", display: true });
    },
  });
}
```

When `sendMessage({ customType: "progress", display: true })` runs, PiDroid
materializes the surface: it looks up the `"progress"` renderer, creates a
`Surface` anchored to the new chat entry, calls your factory, and runs the
returned widget's `render(surface)`. Subsequent interactions arrive at the
widget's `onAction`.

Key points:

- **`content`** is the text the LLM sees for this entry. Use it for a plain-text
  summary of what the surface shows (`"Checklist: 0/3 done"`); the LLM never sees
  the rendered components.
- **`display: true`** makes a visible chat entry. **`display: false`** records an
  entry the LLM/reload can see but draws nothing — used for
  [milestone snapshots](reference.md#persistence-and-reload).
- **`details`** is your typed payload, available as `message.details` in the
  renderer and persisted with the entry. Use it to seed initial state.

For state that must survive a worker restart, your renderer reconstructs current
state from history — see
[Persistence and reload](reference.md#persistence-and-reload).

## Out-of-chat slots

Slots dock a widget outside the chat stream. Use `ctx.ui` (the command/event
**context**, not `pi`) inside a command or event handler:

```typescript
ctx.ui.setWidget(key, factory, { position });   // position: "aboveEditor" | "belowEditor" | "sidebar"
ctx.ui.setHeader(factory);                       // above the chat area
ctx.ui.setFooter(factory);                       // below the chat area
ctx.ui.setWidget(key, undefined, { position });  // pass undefined to clear
```

A slot **factory** has the signature
[`(surface) => SlotWidget`](reference.md#widget-and-slotwidget). It renders into
the surface it is handed and returns a `SlotWidget` (`onAction?` and `dispose?`
are both optional):

```typescript
import { Column, Text, Button } from "@pidroid/widgets";
import type { Surface, SlotWidget, WidgetFactory } from "@pidroid/widgets";

function counterFactory(label: string): WidgetFactory {
  return (surface: Surface): SlotWidget => {
    let count = 0;
    const build = () =>
      Column({
        children: [
          Text(`${label}: ${count}`),
          Button({ child: Text("+1"), action: { event: { name: "inc" } } }),
        ],
      });

    surface.create(build(), { "/count": count });

    return {
      onAction(action) {
        if (action.name === "inc") {
          count++;
          surface.setData("/count", count);
          surface.setComponents(build());
        }
      },
    };
  };
}

// In a command handler:
ctx.ui.setWidget("counter", counterFactory("Above"), { position: "aboveEditor" });
```

Slots are **transient** — they are not persisted. To restore a slot after a
worker restart, recreate it from a `session_start` handler.

## Overlays

`ctx.ui.custom<T>` opens a modal overlay and returns a `Promise<T>`. The factory
gets a third argument, `done(result)`, which closes the overlay and resolves the
promise:

```typescript
const result = await ctx.ui.custom<"confirmed" | "cancelled">(
  (surface, done): SlotWidget => {
    surface.create(
      Column({
        children: [
          Text("Are you sure?"),
          Button({ child: Text("Confirm"), action: { event: { name: "confirm" } } }),
          Button({ child: Text("Cancel"), action: { event: { name: "cancel" } } }),
        ],
      }),
      {},
    );
    return {
      onAction(action) {
        if (action.name === "confirm") done("confirmed");
        else if (action.name === "cancel") done("cancelled");
      },
    };
  },
  { overlay: true, overlayOptions: { width: "600px" } }, // overlayOptions optional
);
```

`OverlayOptions` accepts `width` (default `"480px"`) and `maxHeight` (default
`"80vh"`) as CSS values. For a plain yes/no or a list pick where you don't need
custom layout, prefer a [native dialog](#native-dialogs) instead.

## Using prebuilt widgets

`@pidroid/widgets` ships ready-made widgets so you don't build trees by hand. The
full constructor shapes are in
[reference → Prebuilt widgets](reference.md#prebuilt-widgets). A typical in-chat
checklist:

```typescript
import { ChecklistWidget, reconstructItems } from "@pidroid/widgets";
import type { ChecklistItem } from "@pidroid/widgets";

piX.registerMessageRenderer("checklist", (message, surface) => {
  const details = (message.details as { listId?: string; items?: ChecklistItem[] }) ?? {};
  const listId = details.listId ?? "";
  let items = reconstructItems(piX.ui.history(), listId);  // restore toggles after reload
  if (items.length === 0) items = details.items ?? [];

  const persist = (updated: ChecklistItem[]) =>
    piX.sendMessage({
      customType: "checklist",
      content: "",
      display: false,           // snapshot: LLM/reload sees it, nothing is drawn
      details: { listId, items: updated },
    });

  return new ChecklistWidget({ listId, items }, persist);
});
```

`ChecklistWidget`, `ProgressWidget`, and `FormWidget` are exported from
`@pidroid/widgets`. `CardWidget` exists but is imported directly from
`src/agent/widgets/card-widget` (it is not re-exported by the alias).

## Writing a widget

A widget is worker-side code implementing the
[`Widget` interface](reference.md#widget-and-slotwidget): a `render(surface)` that
draws the initial tree, and an `onAction(action)` that reacts to user input by
patching the surface. Everything stays in the worker — only data operations cross
to the renderer.

```typescript
import { Card, Column, Text, Button } from "@pidroid/widgets";
import type { Surface, Widget } from "@pidroid/widgets";
import type { A2uiActionMessage } from "../ui/a2ui/protocol";

class CounterCardWidget implements Widget {
  private surface?: Surface;
  private count = 0;

  render(surface: Surface): void {
    this.surface = surface;
    surface.create(this.build(), { "/count": this.count });
  }

  onAction(action: A2uiActionMessage): void {
    if (action.name === "inc") {
      this.count++;
      this.surface?.setData("/count", this.count);   // incremental: only the bound Text re-renders
    }
  }

  private build() {
    return Card({
      child: Column({
        children: [
          Text("Counter", { variant: "h3" }),
          Text(`Count: ${this.count}`),
          Button({ child: Text("+1"), action: { event: { name: "inc" } } }),
        ],
      }),
    });
  }
}
```

A few rules that fall out of the
[surface protocol](reference.md#the-surface-protocol):

- **Buttons are the only way an action reaches the worker.** Input components
  (`CheckBox`, `TextField`, `Slider`, …) mutate the data model *locally* and
  silently. To learn about edits without a button, opt into
  [`autoCommit`](reference.md#auto-commit) when you call `surface.create(...)`.
- **Patch the data model for value changes** (`surface.setData`) and **replace
  components only for structural changes** (`surface.setComponents`). A counter
  bound to `/count` needs only `setData`.
- **`onAction` is fire-and-forget.** Do the work, then patch the surface; there
  is nothing to return.

To make a reusable widget, expose it the way `@pidroid/widgets` does — a class
with typed constructor args implementing `Widget` (for in-chat) or a factory
returning a `SlotWidget` (for slots).

## Going lower level

The widgets and the [tree builders](reference.md#tree-builders) are conveniences
over the [surface protocol](reference.md#the-surface-protocol). When you need full
control you can drive a `Surface` directly:

```typescript
surface.create(tree, initialData, options?); // createSurface + updateComponents + seed data model
surface.setData(path, value);                // updateDataModel at a JSON-Pointer path
surface.setComponents(tree);                 // updateComponents (replace structure)
surface.delete();                            // deleteSurface
surface.snapshot();                          // the worker's authoritative data-model copy
```

You can also skip the tree builders and hand-author a flat
[`ComponentNode[]`](reference.md#the-surface-protocol), though the builders exist
precisely so you don't have to. See the reference for the exact wire shapes.

## Native dialogs

For a quick prompt that doesn't warrant a surface, `ctx.ui` exposes
platform-native dialogs that map to native mobile UI (bottom sheets, alerts,
toasts) — no surface machinery:

```typescript
const ok    = await ctx.ui.confirm("Delete file?", "This cannot be undone.");
const pick  = await ctx.ui.select("Choose a branch", ["main", "dev"]);
const value = await ctx.ui.input("New name", "placeholder");
ctx.ui.notify("Saved", "info");            // "info" | "warning" | "error"
ctx.ui.setStatus("build", "compiling…");   // ambient status text
ctx.ui.setTitle("My session");
```

## Imports and the two `ui` namespaces

There are **two** `ui` objects — keep them straight:

- **`pi.ui`** — the [tree builders](reference.md#tree-builders) (`Text`, `Row`,
  `Button`, `bind`, `formatNumber`, …) plus `pi.ui.history()` and
  `pi.ui.registerCompactableType(...)`. This exists so **CJS extensions that
  can't `import`** can still build trees.
- **`ctx.ui`** — the interactive **placement** and dialog methods on a command or
  event context (`setWidget`, `setHeader`, `setFooter`, `custom`, `confirm`,
  `select`, `input`, `notify`, `setStatus`, `setTitle`).

**Which to use:**

- A **TypeScript** extension (the recommended style, like PiDroid's built-ins)
  should `import` builders and widgets from `@pidroid/widgets` directly and use
  `pi.registerMessageRenderer` / `pi.sendMessage` / `ctx.ui`. Cleaner and typed.
- A **user-installed CJS bundle** that cannot resolve `@pidroid/widgets` uses
  `pi.ui.*` for builders. Slot/dialog methods are on `ctx.ui` either way.

See the [reference](reference.md) for the complete component and builder API.
