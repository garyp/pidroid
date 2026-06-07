# UI component reference

The shared vocabulary behind [displaying UI from an extension](extension-ui.md)
and [displaying UI in a conversation](in-chat-ui.md): the component catalog, the
tree builders, data binding and functions, the widget interfaces, the surface
protocol, the prebuilt widgets, and persistence. The two guides link here rather
than repeating it.

Everything here runs in the **agent worker**. The renderer on the main thread
draws what the worker describes; only JSON-serializable data crosses between
them. The underlying protocol is [A2UI](https://a2ui.org) v0.9; PiDroid's catalog
is identified by the URN `urn:pidroid:catalog:v1`. You normally use the builders,
not raw A2UI.

## Table of contents

- [Component catalog](#component-catalog)
- [Tree builders](#tree-builders)
- [Lists and templates](#lists-and-templates)
- [Data binding](#data-binding)
- [Functions](#functions)
- [Actions](#actions)
- [Validation (checks)](#validation-checks)
- [`Widget` and `SlotWidget`](#widget-and-slotwidget)
- [The surface protocol](#the-surface-protocol)
- [Auto-commit](#auto-commit)
- [Prebuilt widgets](#prebuilt-widgets)
- [Persistence and reload](#persistence-and-reload)
- [Theming](#theming)
- [What you cannot do](#what-you-cannot-do)

## Component catalog

These are the only component types the renderer can draw. You reference them by
name (the [builders](#tree-builders) do this for you); you cannot add new types
from an extension.

| Component | Role | Key props |
|---|---|---|
| `Text` | Styled text / headings | `text`, `variant` (`h1`–`h5`, `body`, `caption`) — headings are `Text` with a `variant`, there is no `Heading` |
| `Row`, `Column` | Layout containers | `children` (id refs); optional `justify` / `align` |
| `List` | Data-bound repeating container | `children` as a template (see [Lists](#lists-and-templates)) |
| `Card` | Container with a single child | `child` (one id ref) |
| `Image` | Image | `url`, `description` (alt text), `width`, `height` |
| `Icon` | Material Symbols glyph | `name` (e.g. `"check_circle"`) |
| `Divider` | Separator | optional `axis` |
| `ProgressBar` | Display-only progress (0–1) | `value`, `label` — PiDroid addition; not interactive |
| `Button` | The only component that sends an action | `child` (one id ref), `action`, `checks` |
| `CheckBox` | Single labelled toggle | `label`, `value` — note the capital **B** |
| `TextField` | Text entry | `label` (required), `value`, `variant` (`shortText`/`longText`/`number`/`obscured`), `placeholder`, `validationRegexp` |
| `ChoicePicker` | Single- or multi-select | `options`, `value` (always `string[]`), `variant` (`mutuallyExclusive`/`multipleSelection`) — there is no `MultipleChoice` |
| `DateTimeInput` | Date/time picker | `value` (ISO-8601), `enableDate`, `enableTime` |
| `Slider` | Interactive numeric range | `value`, `max` (required), `min`, `step` |

Input components (`CheckBox`, `TextField`, `ChoicePicker`, `DateTimeInput`,
`Slider`) write their value into the **local** data model silently. Only a
`Button` sends anything to the worker — unless you enable [auto-commit](#auto-commit).

## Tree builders

Import from `@pidroid/widgets` (TypeScript extensions) or use `pi.ui.*`
(CJS bundles). Builders return a `TreeNode`; `Surface.create` /
`Surface.setComponents` flatten the tree into the wire format for you.

```typescript
import {
  Text, Row, Column, Card, Button, List, Image, Icon, Divider, ProgressBar,
  CheckBox, TextField, ChoicePicker, DateTimeInput, Slider,
} from "@pidroid/widgets";

Text(value, props?)                                  // value: string | binding | function-call
Row({ children, props? })
Column({ children, props? })
Card({ child, props? })                              // single child node
Button({ child, action, checks?, props? })           // child + action are required
List({ path, itemTemplate })                          // see Lists and templates
Image({ url, description?, width?, height? })
Icon({ name })
Divider(props?)
ProgressBar({ value, label? })                        // value 0–1

CheckBox({ label, value, checks? })
TextField({ label, value?, variant?, placeholder?, validationRegexp?, checks? })
ChoicePicker({ options, value, variant, label?, checks? })
DateTimeInput({ value, enableDate?, enableTime?, label?, checks? })
Slider({ value, max, min?, step?, label?, checks? })
```

Notes:

- `Button` **requires** an explicit `child` node and `action` — it throws
  otherwise; there is no label-to-`Text` shortcut.
  `Button({ child: Text("OK"), action: { event: { name: "ok" } } })`.
- `Card` and `Button` take a single `child`; `Row`/`Column` take a `children`
  array.
- `Text` headings: `Text("Title", { variant: "h3" })`.

## Lists and templates

`List` renders one instance of a template per element of a data-model array. The
template's bindings resolve **per element** (relative paths, no leading slash):

```typescript
Column({
  children: [
    List({
      path: "/items",                       // a data-model array
      itemTemplate: CheckBox({
        label: bind("label"),               // per-element field
        value: bind("done"),                // per-element field
      }),
    }),
  ],
});
// seed: surface.create(tree, { "/items": [{ id, label, done }, ...] })
```

This is the idiomatic way to render data-bound, variable-length lists (the
[`ChecklistWidget`](#prebuilt-widgets) is built this way). For a fixed structure,
just nest builders directly.

## Data binding

`bind(path)` makes a component property read from the surface data model instead
of a literal. Paths are JSON Pointers (`"/count"`, `"/items/0/done"`); inside a
list template they are element-relative (`"label"`).

```typescript
Text(bind("/title"));                       // text comes from /title
CheckBox({ label: "Done", value: bind("/done") });
```

Patch the model (`surface.setData("/title", "Hi")`) and only the components bound
to that path re-render. The worker holds the authoritative copy of the model;
the renderer keeps its own for display, and the two converge.

## Functions

Computed/derived values without a round-trip to the worker. Reference a function
**by name only** — the implementation lives in the renderer (you can never ship
function code). Imported from `@pidroid/widgets` / `pi.ui`:

```typescript
// Formatting
formatString("Hello ${/name}!")                  // interpolates data-model paths
formatNumber(bind("/count"), { grouping: true })
formatCurrency(bind("/price"), "USD")
formatDate(bind("/ts"), "MMMM d, yyyy")          // CLDR pattern
pluralize(bind("/n"), { one: "item", other: "items" })

// Boolean / arithmetic / comparison / string predicates
and(...), or(...), not(x)
add(a, b), subtract(a, b), multiply(a, b), divide(a, b)
equals(a, b), notEquals(a, b), greaterThan(a, b), lessThan(a, b)
contains(s, sub), startsWith(s, p), endsWith(s, suf)

// Escape hatch for any registered function
call(name, args, returnType?)
```

```typescript
Text(formatNumber(bind("/count"), { grouping: true }));   // "1,234"
```

## Actions

A `Button`'s `action` is the only path from a user interaction to the worker. Two
forms:

```typescript
// Server event — routed to your widget's onAction(action)
Button({
  child: Text("Toggle"),
  action: { event: { name: "toggle", context: { index: 2 } } },
});

// Local function call — runs in the renderer, the worker is NOT notified
Button({ child: Text("Open A2UI"), action: openUrl("https://a2ui.org") });
```

For a server event, `context` values may be literals or `bind(...)`/`{ path }`
references; each binding is resolved against the current model and the **resolved
value** is sent in `action.context`. Your `onAction(action)` receives
`{ name, context, surfaceId, sourceComponentId, timestamp }`.

`openUrl(url)` is a built-in local function — the click opens the URL and your
widget never hears about it.

## Validation (checks)

Interactive components and `Button`s accept `checks: CheckRule[]`, each
`{ condition, message }`, evaluated in the renderer before an action commits.
`required(path)` is provided; conditions can also be any boolean
[function](#functions).

```typescript
TextField({
  label: "Name",
  value: bind("/name"),
  checks: [{ condition: required("/name"), message: "Name is required" }],
});
// Put the same check on the submit Button to actually gate the action —
// field-level checks show inline messages, button-level checks block commit.
```

A failed check produces a framework-level validation error; it is **not** routed
to your widget (there is no `onError`).

## `Widget` and `SlotWidget`

In-chat surfaces use `Widget`; slots and overlays use `SlotWidget`.

```typescript
interface Widget {
  render(surface: Surface): void;            // draw the initial tree
  onAction(action: A2uiActionMessage): void; // react to user actions
}

interface SlotWidget {
  onAction?(action: A2uiActionMessage): void; // optional
  dispose?(): void;                           // optional; runs on teardown
}

type WidgetFactory     = (surface: Surface) => SlotWidget;
type OverlayFactory<T> = (surface: Surface, done: (result: T) => void) => SlotWidget;

// In-chat renderer factory:
type MessageRendererFactory = (message: CustomMessageLite, surface: Surface) => Widget;
```

`CustomMessageLite` is `{ entryId, customType, display, content, details }` — the
custom message that anchored the surface.

## The surface protocol

A `Surface` is the worker-side handle for one rendered region. Its methods map to
the A2UI wire operations; you usually call them through the [builders](#tree-builders).

```typescript
class Surface {
  surfaceId: string;
  create(tree, initialData, options?): void;  // createSurface + updateComponents + seed data model
  setData(path, value): void;                  // updateDataModel at a JSON-Pointer path
  setComponents(tree): void;                   // updateComponents (replace structure)
  delete(): void;                              // deleteSurface
  snapshot(): Record<string, unknown>;         // the worker's authoritative data model
}
```

- `create(...)` is called once, at the start of `render`. `options` accepts
  `{ autoCommit?, sendDataModel? }` (see [Auto-commit](#auto-commit)).
- Use `setData` for **value** changes (cheap, incremental) and `setComponents`
  for **structural** changes (adding/removing components).
- Hand-authoring the flat `ComponentNode[]` (each `{ id, component, ...props }`,
  exactly one with `id: "root"`, children referenced by id) is possible but
  rarely necessary — the builders + `create`/`setComponents` produce it.

## Auto-commit

By default, edits to input components stay local and silent; only a `Button`
notifies the worker. Pass `{ autoCommit: true }` to `surface.create(...)` and the
renderer fires a standard `"$autoCommit"` action on **every** bound-value change,
so your widget learns about edits without a button per change:

```typescript
surface.create(tree, initialData, { autoCommit: true });

onAction(action) {
  if (action.name === "$autoCommit") {
    const { path, value } = action.context as { path: string; value: unknown };
    this.surface.setData(path, value);   // reflect into the authoritative model
    return;
  }
  // …handle named events…
}
```

This is how [`FormWidget`](#prebuilt-widgets) and [`ChecklistWidget`](#prebuilt-widgets)
keep the worker's model in sync as the user types/toggles. (`sendDataModel: true`
is a related, rarer option that attaches the whole model to each message.)

## Prebuilt widgets

From `@pidroid/widgets` unless noted. They compose the catalog so you don't
hand-build trees.

```typescript
// In-chat checklist with persisted toggles. Second arg persists changes
// (typically a display:false sendMessage). Uses autoCommit internally.
new ChecklistWidget({ listId: string, items: ChecklistItem[] }, persist: (items) => void)
// ChecklistItem = { id: string; label: string; done: boolean }

// Display-only progress. Call advance(0–1) to update in place.
new ProgressWidget({ title: string, iconName: string, description?: string })
//   .advance(value: number)

// A simple form (TextField/CheckBox/ChoicePicker/DateTimeInput/Slider + Submit),
// onSubmit receives the data-model snapshot. Uses autoCommit internally.
new FormWidget({ title: string, onSubmit?: (data) => void })

// Title + body + action buttons. Imported directly (NOT via @pidroid/widgets):
//   import { CardWidget } from "../agent/widgets/card-widget";
new CardWidget({ title?: string, body: string, actions?: { label, event }[], onAction?: (event) => void })
```

`ChecklistWidget`, `ProgressWidget`, and `FormWidget` implement `Widget`, so you
return them from a `registerMessageRenderer` factory. To use one in a slot, wrap
it: `(surface) => { widget.render(surface); return widget; }`.

## Persistence and reload

Surface operations (`create`/`setData`/`setComponents`) are **rendering state**.
They are applied in memory and **never** written to the session JSONL. The
session changes only when an extension calls `pi.sendMessage()`.

Consequences:

- A checklist with 100 toggles writes **nothing** to history unless you choose to
  record milestones.
- To let the LLM (and a reload) know about a meaningful change, send an explicit
  message — visible or not:

  ```typescript
  // Milestone the LLM should see, no visible bubble:
  pi.sendMessage({ customType: "checklist", display: false,
                   content: "Groceries: 3/3 checked", details: items });
  ```

- After a worker restart, surfaces are **rebuilt from history**. Your renderer
  factory reconstructs current state before rendering. `reconstructFromHistory`
  removes the boilerplate:

  ```typescript
  import { reconstructFromHistory } from "@pidroid/widgets";
  // returns Map<key, latest details> for a customType, keyed by keyFn
  const current = reconstructFromHistory(pi.ui.history(), "checklist", (d) => d.listId);
  ```

  (`reconstructItems(history, listId)` is the checklist-specific shortcut.)

- To bound history growth from repeated `display:false` snapshots, register the
  type as compactable: `pi.ui.registerCompactableType(customType, keyFn)` keeps
  only the latest snapshot per key at boot. Default is no compaction.

`surface.delete()` tears a surface down. For an in-chat surface the anchor entry
remains as a record; emit a final `display:false` message for clean narrative
closure if it matters to the LLM.

## Theming

Theming is **renderer-side**, driven by PiDroid's app theme (light/dark, accent)
via host CSS variables. Widgets do not send a theme over the wire. To influence
appearance, use a component `variant` (e.g. a `Text` `variant: "h3"`), not a
per-surface theme.

## What you cannot do

- **Add a component type.** The catalog is fixed; compose from existing
  components or wrap the pattern in a [widget](extension-ui.md#writing-a-widget).
  Adding a real component type is a renderer change, not an extension change.
- **Ship rendering code across the worker boundary.** Only data crosses; this is
  the security property that lets untrusted extensions render UI safely.
- **Get notified of input edits without `Button` or `autoCommit`.** Inputs mutate
  the local model silently by design.
- **Have the LLM emit a surface directly.** See
  [in-chat-ui.md → Current limitations](in-chat-ui.md#current-limitations).
