# Extension UI

How an extension shapes what the user sees and does in the app: commands in the composer's `/` sheet, surfaces in the chat screen's UI slots, dialogs in place of the composer, taps on those surfaces, and the older ways (tool views, generated UI, pinned surfaces). Read [extensions.md](extensions.md) first: this page assumes you know `definePiDroidExtension`, `package.json` and the test sandbox. An extension that needs no UI does not need this page.

An extension cannot ship Flutter code. It describes UI as A2UI components (JSON) and the app draws them. Everything an extension puts on screen is drawn inside the app's frame for agent content, a plain box that marks it as content an agent wrote, not part of the app; the app's own controls (approval cards, the header of a dialog, which names the extension) are outside it and no extension can draw or answer them.

An extension's commands, tap handler and always-shown surfaces are fields of its object, made with `definePiDroidExtension` and exported as the entry's default (see [Writing an Extension](extensions.md#writing-an-extension)):

```typescript
import { definePiDroidExtension } from "pidroid:extension";

export default definePiDroidExtension({
  name: "plan-notes",
  tools: [],
  commands: { plan: { description: "Keep a plan above the composer", handler: plan } },
  onAction: tick,
  slots: [{ slot: "status", key: "hint", surface: hintSurface }],
});
```

| Field | What it does |
|---|---|
| `commands` | Commands in the composer's `/` sheet, by name (see [Commands](#commands)) |
| `onAction` | Handles taps on the extension's slot surfaces (see [Taps](#taps)) |
| `slots` | Surfaces every conversation shows, set at each load (see [UI slots](#ui-slots)) |

What changes while something runs goes through `pidroid:ui`:

```typescript
import { ask, setSlot, updateSlot } from "pidroid:ui";
```

| Function | What it does |
|---|---|
| `setSlot(slot, key, surface, opts?, context?)` | Draws an A2UI surface in a UI slot, or with `surface` undefined removes it (see [UI slots](#ui-slots)) |
| `updateSlot(slot, key, path, value, opts?, context?)` | Changes one value in a slot surface's data model |
| `ask(surface, opts, api, context)` | Asks the user from a tool (see [Dialogs from a tool](#dialogs-from-a-tool)) |

Each extension gets its own instance of the module. These are calls made inside a tool, hook, command or tap: a `setSlot` at the top level of a module is refused (use `slots`).

An extension with only commands or surfaces has no tools: give `tools: []`, or leave `tools` out.

A complete small extension with commands, slot surfaces and taps is `/resources/examples/extensions/plan-notes/`; it is the worked example for the rest of this page.

## Table of Contents

- [Commands](#commands)
- [UI slots](#ui-slots)
- [Custom input and dialogs](#custom-input-and-dialogs)
- [Taps](#taps)
- [Approvals in commands and taps](#approvals-in-commands-and-taps)
- [App actions](#app-actions)
- [Tool views](#tool-views)
- [Generated UI](#generated-ui)
- [Pinned surfaces](#pinned-surfaces)
- [Testing](#testing)

## Commands

```typescript
definePiDroidExtension({
  name: "plan-notes",
  commands: {
    plan: {
      description: "Ask for the steps of a plan and keep them above the composer",
      handler: async (args, ctx) => {
        // args: the text the user typed in the composer before choosing the command
        // ctx:  the run's context (see below)
      },
    },
  },
});
```

- **Name:** `^[a-z][a-z0-9-]{0,31}$`: a lowercase letter, then up to 31 lowercase letters, digits and `-`. Any other name refuses the version with `invalid: …`. `description` is a string, shown in the sheet (cut to 200 characters). The app lists at most 256 commands across all extensions: a report of more is refused whole, the `/` sheet keeps the previous list, and the runtime logs a warning.
- **Where it shows:** the `/` button next to the composer (or `/` typed first in an empty field) opens a sheet whose **Commands** section lists every extension's commands, each with its description and its extension's name, before the prompts and skills. Choosing one runs it at once, with the text in the composer as `args` (trimmed), and clears the composer.
- **Clashes:** a name that only one extension has is listed bare, `/plan`. When several extensions have the same name, every one of them is listed with a suffix counted from 1 in extension load order: `/review:1`, `/review:2`.
- **Runs:** each choice starts one run of the handler, a Durable task of PiDroid's (`pidroid.ext-run`) that belongs to the conversation. Commands run whether or not the agent is busy. The Stop button and a conversation's abort end the conversation's runs, as does disabling, uninstalling or replacing the extension.
- **In the chat:** a command run shows as a row, "Ran /&lt;label&gt; · &lt;extension&gt;" with the text typed after it and the run's status (Running, Waiting for approval, Done, Failed, Stopped). The run's approval cards attach to that row, as a tool call's cards attach to its row. The model does not see the row.
- **The context** (`ctx`, a `RunContext`, the same for commands and taps):

  | Field | Meaning |
  |---|---|
  | `ctx.conversationId` | The conversation the run belongs to |
  | `ctx.signal` | An `AbortSignal`, aborted when the run is stopped. Pass it to `fetch` (see [Approvals in commands and taps](#approvals-in-commands-and-taps)) |
  | `ctx.ui.notify(message, level?)` | A transient message in the app (a snackbar) naming the extension; `level` is `"info"` (default), `"warning"` or `"error"`. At most three messages per run, plus the run's failure message, which always shows; each cut to 300 characters |
  | `ctx.ui.custom`, `select`, `confirm`, `input` | Dialogs in place of the composer (see [Custom input and dialogs](#custom-input-and-dialogs)) |
  | `ctx.sendUserMessage(text, opts?)` | Sends `text` to the conversation as the user's own message |
  | `ctx.memo(name)`, `ctx.memo(name, value)` | A value the run keeps across reruns (see [the rerun rule](#the-rerun-rule)): `await ctx.memo("order", crypto.randomUUID())` stores `value` unless the run already has one under `name`, and returns the stored value; `await ctx.memo("order")` reads it (`undefined` if none). You get a copy you may change. The value must be JSON; an empty name, or a value that is not JSON (`undefined` included), fails with `invalid: …` |

- **`sendUserMessage`:** `opts.deliverAs` applies while the agent is answering: `"followUp"` (the default) waits for the answer to end and starts the next one, `"steer"` joins the current answer after its tool round. `opts.triggerTurn: false` never starts an answer: the message is added to the conversation and the model reads it with the next message the user sends.
- **Failures:** a handler that throws (or a command whose extension failed to load) ends the run, and the error shows as a snackbar naming the extension. `notify` messages and run failures are the only way a run speaks to the user besides its surfaces and dialogs.

## UI slots

A slot is a place in the chat screen where an extension's surface shows. `setSlot` puts a surface there under a `key` the extension picks; setting the same slot and key again replaces it, and `undefined` removes it. A surface every conversation shows (a status segment) goes in the extension object's `slots` instead, as `{ slot, key, surface, order? }`: each load sets it again, and a version that no longer declares it removes it. `slots` entries are global, take the same checks as `setSlot` and can be changed with `updateSlot`.

```typescript
await setSlot("status", "count", {
  components: [{ id: "root", component: "Text", variant: "caption", text: { "@path": "/label" } }],
  data: { label: "Plan 0/3" },
}, { conversationId });
await updateSlot("status", "count", "/label", "Plan 1/3", { conversationId });
await setSlot("status", "count", undefined, { conversationId }); // remove it
```

A surface is `{ components, data?, catalogId? }`. `components` is a flat A2UI v1.0 component list with one component whose `id` is `root` (the same form `pidroid.toolViews` components take; the a2ui skill, `/resources/skills/a2ui/SKILL.md`, lists every component and function). Every component `id` must be an identifier as A2UI v1.0 defines it (UAX #31): letters, digits and `_`, not starting with a digit, so `step_1` and not `step-1`. A2UI refuses any other id, and the app then shows "This surface can't be shown." instead of the surface. `data` is the data model the components bind to with `{ "@path": "/label" }`. `catalogId` defaults to `pidroid-app`, the app's catalog: everything the chat's catalog and the charts catalog have, plus the [app actions](#app-actions). It may also be the basic catalog's id, `https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json`.

`updateSlot(slot, key, path, value)` sets `value` at a JSON Pointer in that surface's data, as A2UI's `updateDataModel` does (`null` removes an object key; `undefined` throws). It rejects with `NotFound: …` when the extension has no surface at that slot, key and scope. Both calls reject, and change nothing, with `invalid: …` (a bad slot, key, surface or path) or `LimitExceeded: …` (past a limit below).

| Slot | Kind | Holds | Size |
|---|---|---|---|
| `status` | stacking | one segment per extension key, side by side in the status row | one line high; each segment shares the width and is cut to fit |
| `statusLine` | last-wins | replaces the whole status row | one line high |
| `aboveComposer` | stacking | one widget per key, above the composer | 160 dp each; taller content scrolls inside its frame |
| `belowComposer` | stacking | the same, below the composer | the same |

- **Stacking** slots show every extension's every key, ordered by `opts.order` (a number, default 0), then by extension load order, then by key.
- **Last-wins** (`statusLine`): the surface of the extension that set it last. Removing it (`undefined`) shows the previous holder's surface again if one is still held, else the status segments. While any `statusLine` is shown, the `status` segments are hidden, including PiDroid's own model segment: replace the line only when you mean to take over the whole row.
- **The widget stacks:** each (`aboveComposer`, `belowComposer`) takes at most 40% of the screen's height on its own, then scrolls. A slot with nothing in it takes no height.
- **The built-in status segment:** PiDroid's own `status-line` extension holds a `status` segment with key `model`: the provider, folder, model, thinking level and context use, which opens the model picker when tapped. Add your own segment beside it with `status`.
- **Scope:** without `opts.conversationId` a surface shows in every conversation; with it, only in that conversation. A conversation-scoped surface hides a global one with the same slot, key and extension. `updateSlot` takes the same `opts.conversationId` and changes the entry of that scope. Slots show only for the conversation that is open: on Home, Inbox and Settings no slot shows.
- **Ownership:** a surface belongs to the extension that set it, under its `(slot, key, scope)`. An extension changes and removes only its own. Slot surfaces do not show the extension's name; only a dialog's header does.
- **Limits:** at most 8 keys per extension per slot (across scopes); components plus data at most 32 KiB per surface; one `updateSlot` value at most 64 KiB; `key` and `conversationId` match `^[A-Za-z0-9_-]{1,64}$`. Rust accepts every update but pushes slot changes to the app at most 4 times a second (the newest wins), so an extension that updates fast costs the UI nothing extra.
- **Lifecycle:** surfaces survive restarts of PiDroid's runtime and the app. They disappear when the extension is turned off or uninstalled (also when it fails to load and PiDroid turns it off). An extension that is still on but did not load at a start, such as one waiting for its re-test after a PiDroid update, keeps them; taps on them fail with an error snackbar until it loads. Nothing else re-sends a surface for you: put the global ones in `slots` (each load sets them again), set the others once from a command or tap, and update them; set a surface again only to change its components.
- **Authorization:** `setSlot` and `updateSlot` need `write /ui/surfaces`, which is allowed by default.
- **Trust:** Rust names the extension that owns a surface from the call's lease when `setSlot` runs inside a tool call (pass the tool's `context` as the last argument). Outside a tool call, in a command, a tap, a hook or a background task, the name comes from the module instance, which is advisory: a hostile extension could claim another's name. The frame the app draws around every surface tells the user the content is not the app's own.

### The `/app` branch

Every slot surface's data model has a read-only branch the app fills, `/app`, so a surface can show live conversation data without any JS running: bind to it like any path, `{ "@path": "/app/conversation/modelName" }`. Token counts keep updating while the runtime is suspended. `setSlot` with a `data` that has an `app` key, or `updateSlot` with a path at or under `/app`, is refused with `invalid: /app is the app's`.

`/app/conversation` holds:

| Field | Meaning |
|---|---|
| `provider`, `providerLabel` | The provider's id and display name (empty before the runtime reports an agent) |
| `model`, `modelName` | The model's id and display name |
| `modelLabel` | `modelName`, or `Choose model` when the conversation has no model |
| `thinkingLevel` | The thinking level (empty when unknown) |
| `contextTokens`, `contextWindow` | Tokens in use and the model's window (`null` when unknown) |
| `contextText` | The two as text, `12k / 200k`, with `–` for an unknown count |
| `folder`, `folderName`, `folderPrefix` | The working folder, its last path segment (empty for `/workspace` and for the conversation's own folder under `/workspace/conversations`), and `folderName · ` or empty |
| `statsSuffix` | ` · thinking <level> · <contextText>`, or empty before the conversation has an agent |
| `busy` | `true` while the agent is answering |

The built-in status segment, `runtime-js/src/builtins/status-line/index.ts`, is a worked example of a slot that binds only to `/app` and so never needs updating.

## Custom input and dialogs

A command or tap handler can ask the user a question. The dialog shows in place of the composer, takes at most 50% of the room the chat has (its content scrolls), and is headed "&lt;extension&gt; extension asks", with a Cancel button that the app draws. Its title is cut to 80 characters. Only one dialog shows per conversation: a second request waits behind the first. A dialog shows only while its conversation is the open tab: for another conversation it waits, and that conversation's row in the drawer shows a "Waiting for you" badge until it is answered. Cancelling (the Cancel button or Android's Back) answers with nothing.

```typescript
const name = await ctx.ui.input("New note", "Title");            // string | undefined
const ok = await ctx.ui.confirm("Delete", "Delete this note?");  // boolean (false on cancel)
const pick = await ctx.ui.select("Which?", ["Red", "Blue"]);     // the option | undefined
const answer = await ctx.ui.custom({ components, data }, { title: "Rate it" }); // { name, context } | undefined
```

- `select(title, options)`: one button per option (at least one, each a string); resolves with the option tapped.
- `confirm(title, message)`: the message with No and Yes; `true` for Yes.
- `input(title, placeholder?)`: a text field and OK; resolves with the text.
- `custom(surface, opts?)`: your own surface, `{ components, data?, catalogId? }` as for a slot (the same limits; `catalogId` defaults to `pidroid-app`). It resolves with the A2UI action of the first component the user taps that has an `event` action: `{ name, context }`, the `context` with its `{ "@path": … }` bindings resolved. Put the values you want in the context: `action: { event: { name: "rate", context: { stars: { "@path": "/stars" } } } }`.

### The rerun rule

A dialog ends the run's step: the run sleeps until the user answers, holding no process, also across restarts of PiDroid. When the answer arrives, **the handler runs again from the top**. Each dialog it already passed returns its stored answer at once, so the handler reaches the next unanswered dialog (dialogs are numbered in call order). You write straight-line code, and PiDroid does the rest, with these consequences:

- Code before a dialog runs again on every wake. Keep it free of side effects, or put the side effects after the last dialog. A slot set before a dialog is set again (harmless if it is the same surface); a counter incremented before a dialog counts every wake.
- To make a side effect before a dialog safe to repeat, or to keep a value the same on every pass, use `ctx.memo`. The first value stored under a name wins, and every later pass (also after a restart of PiDroid) gets it back: `const id = await ctx.memo("order", crypto.randomUUID());` is the same `id` on every pass, so passing it to an external call as its idempotency key makes the repeats one call. `ctx.memo("order")` reads the value without storing one. Memos belong to the run; a new run starts with none.
- `ctx.sendUserMessage` is deduplicated for you: each call gets an id from the run and its place among the run's `sendUserMessage` calls, and the conversation drops the repeat. Keep the calls in the same order on every pass.
- `ctx.ui.notify` before a dialog shows again on each wake. Notify after the last dialog. The three-message cap counts across wakes, so repeats can use it up and drop your later messages (the run's failure message is exempt and always shows).
- Await one dialog at a time. Do not race a dialog against anything (`Promise.race`, `Promise.all` of two dialogs): the run parks at the first dialog that needs an answer, and only that one shows.
- Make the handler decide the same way on every pass. The answers are the same, but `Date.now()`, `Math.random()` and anything read from outside can differ between passes.
- A run is bound to the extension version it started on. If the extension is disabled, uninstalled or replaced, its runs are aborted and their dialogs cleared, so an answer never reaches code that changed.

```typescript
handler: async (args, ctx) => {
  const steps: string[] = [];
  while (steps.length < 8) {
    const step = await ctx.ui.input("Plan", "Next step (empty to finish)"); // answered ones return at once
    if (!step?.trim()) break;
    steps.push(step.trim());
  }
  // The last dialog is answered: side effects belong here, once.
  await ctx.sendUserMessage(`My plan: ${steps.join("; ")}`, { triggerTurn: false });
},
```

### Dialogs from a tool

A tool can ask the user too, with `ask` from `pidroid:ui`. The dialog is the same: in place of the composer, listed in the Inbox, and it waits without holding a process, also across restarts. It is headed "Assistant (&lt;extension&gt; extension) asks", because a tool call is the assistant acting and the user sees whose tool it is; `package.json` cannot change the header. An extension that runs a tool which asks (with `executeTool`, such as `ask_user`), or that changes such a call's arguments, is named the same way. Unlike a command's or tap's dialog, Back does not dismiss it: only its close button does.

```typescript
import { ask } from "pidroid:ui";

execute: async (args, api, context) => {
  const q = await ask(surface, { title: "Rate it" }, api, context);
  if (q.park) return q.park;       // Pi Durable runs execute() again once the user has answered
  const answer = q.answer;         // { name, context }, or undefined for a cancel
  // ...
}
```

- `surface` is what `ctx.ui.custom` takes. Never build its components from text the model wrote as JSON or markup: dialogs get the `pidroid-app` catalog, whose functions act on the app. Put the model's words only in texts of components you write yourself, or set `catalogId` to the basic catalog.
- A call asks one question. `execute` runs again from the top, so make the tool `replay: "safe"` and keep what comes before `ask` safe to repeat.
- The built-in `ask_user` tool is a short example.

## Taps

The extension object's `onAction` handles taps on the extension's own slot surfaces: a component whose action is an A2UI `event`.

```typescript
definePiDroidExtension({
  name: "plan-notes",
  onAction: async (action, ctx) => {
    // action.name, action.context: the tapped component's event
    // action.slot, action.key:     the surface that was tapped
    // ctx: the same run context as a command's
  },
});
```

- The handler runs once per tap, in its own run, on the extension that holds the tapped surface (Rust looks the owner up in its own store, not in the message). With no `onAction`, a tap ends its run with an error snackbar.
- `action.context` holds the values the component declared, with `{ "@path": … }` bindings resolved at the moment of the tap. A handler should keep no state that a restart would lose: `plan-notes` keeps the plan in the widget's data model and binds each button's context to it (`step: { "@path": "/steps/0" }`), so a tap carries its step's index and the plan as the surface shows it. A second tap that lands before the app has shown the first one's change sees the old values: taps on two different steps both stick, but the count stays off by the missed tap until the next tap, and two quick taps on one step count once.
- An action that is a `functionCall` (such as `openModelPicker`) runs in the app and never reaches `onAction`.
- Taps usually finish in one step. They may use dialogs and `sendUserMessage` like a command, and follow the same [rerun rule](#the-rerun-rule). A tap's run shows as a chat row ("Action &lt;name&gt; · &lt;extension&gt;") only if it asks the user for approval, so ordinary taps on a status segment or widget do not fill the chat.
- A handler that throws ends its run, and the error shows as a snackbar naming the extension.
- **CPU:** a handler's JavaScript gets 2 s of CPU between awaits on the host (`RuntimeLimits.cpu_slice`); time spent waiting for the host, a dialog or the user does not count, and each await starts a new 2 s. A longer synchronous stretch (a big loop, parsing a huge string) is not a local error you can catch: it stops PiDroid's whole JavaScript runtime, which restarts, and that cuts off every extension's in-flight work, not only this run. When PiDroid can tell which extension was running, it turns that extension off with a notice ("it used too much time or memory"); if it cannot tell, and this happens twice in a row, PiDroid starts the runtime without installed extensions and says so. Keep handlers short: do heavy work in small chunks with an `await` between them, or push it into a host call. This holds for commands and tools alike.

## Approvals in commands and taps

A run's requests that need the user's approval (a `fetch`, a file write) go through the same checks as a tool call's, and ask on approval cards that attach to the run's row in the chat. Pass the run's signal to `fetch`, as a tool passes its call's signal, so the request names the run:

```typescript
const res = await fetch(url, { signal: ctx.signal });
```

A request made without the signal belongs to no run: it gets no card, fails with `CapabilityRequired: <capability>` and leaves a notice in the Inbox, as for a tool call. Capabilities declared in `pidroid.capabilities` belong to tools; a command or tap has none to declare, so its requests ask when they happen. The user can allow a request once, for an hour or always, as for a tool.

A run that waits on a card, like one that waits on a dialog, holds no process: PiDroid may close while the card is open, and the answer reopens it. The run's handler then runs again from the top, as after a dialog (see [the rerun rule](#the-rerun-rule)), and its request finds the answered card.

## App actions

A surface may call functions that act on the app itself. They are functions of the `pidroid-app` catalog, run in the app without reaching JS, and need a user tap: a tap on a button runs them, a dynamic value does not.

| Function | Effect |
|---|---|
| `openModelPicker()` | Opens the app's model picker for the current conversation: the model, thinking level and folder |

`openModelPicker` is the only app action. Use it as a button's action:

```typescript
{ id: "root", component: "Button", child: "label",
  action: { functionCall: { "@call": "openModelPicker", args: {} } } },
{ id: "label", component: "Text", text: { "@path": "/app/conversation/modelLabel" } },
```

Only slot surfaces and dialogs get the `pidroid-app` catalog. A chat surface (`render_ui`) cannot name it, and a model cannot open app screens that way.

## Tool views

In `package.json`, `pidroid.toolViews` says how each tool's rows look in the chat. A view is `{ displayName, icon, summary, components? }`. `icon` is one of `file`, `search`, `web`, `share`, `open`, `bell`, `ui`, `tool`, `key`, `code`, `event`. `summary` is a one-line pattern with `{args.<key>}` and `{details.<key>}` placeholders (top-level strings and numbers; a missing key renders empty; cut to 120 characters). `components`, optional, is a flat A2UI v1.0 component list with one `root`, bound to the data model `{ args, details, output, status }`. Rendering is a pure function of these: no extension code runs to draw a row. Without a view, a row shows the tool name, an argument summary, its status and output.

### Keeping a call in view

The chat folds each run of thinking and tool calls between two pieces of the assistant's text into one line. A call that holds something for the user, such as the answer they gave to its question, can stay out of that fold: put `_keepVisible: true` in its result's `details`. An extension whose view the user is meant to see sets it; a view, with or without `components`, folds like any other call until then, and shows when the run is opened. Its row then shows on its own, as content, and ends the run of steps. Any tool may do this, with or without a view; the view's `summary` is what the row's one line says. Use it sparingly, since everything else folds so that the conversation stays readable. Only the transcript's calls count: a call made from a script is listed inside the script's row.

### Listing a tool's own calls

A tool that makes other calls can list them in `details.calls`, live (with `api.details()`) and in its result. The chat draws each as a slim line inside the tool's row, like a direct call's. Any tool may do this; `codemode` does.

| Field | Value |
|---|---|
| `name` | The tool called. A built-in tool is shown with its view's name, icon and summary. |
| `status` | `ok`, `error` or `cancelled` once the call ended; `pending`, `running`, `sleeping` or `waiting` while it runs. |
| `args` | Optional string: the arguments as compact JSON, which may be cut short. Text that does not parse is taken to be cut. |
| `argsCut` | Optional `true`: values in `args` were shortened, though it is still JSON. |
| `subject` | Optional string: what the call acted on. It is the summary when the view gives none, and is shown with the arguments when they were cut. |
| `error` | Optional string: why the call failed. |
| `details` | Optional object: the call's `details`, as its tool reports them. Its top-level strings and numbers fill the view's `{details.<key>}` placeholders. A script's rows carry short values only, and only while the call runs. |
| `taskId` | Optional string: the call's task while it runs. A pending approval of that task marks the line with a hand icon, labelled "Waiting for you". |

While the tool's call runs, its row shows every listed call, and so does an expanded row. Once it has finished, a collapsed row shows only the failed (`error`) calls, so one with none is a single line. A row shows ten calls at first, then a "Show N more" line: those waiting for approval are picked first, then the failed, then the running, sleeping and waiting, then the newest others, and they keep their order. Each call is one line, with its status in words at the end unless it is done, pending or waiting for approval (the row's line and the card say that). A `waiting` status reads "Waiting": only a pending approval reads "Waiting for you". A tap on a call shows its arguments and error, and says when the arguments were shortened; results are not listed. The lines are drawn only when the tool's view has no `components` and every entry has a string `name` and a `status` from the list; otherwise none is. Keep the details small: a row's details over 64 KiB are dropped.

## Generated UI

The model draws interactive UI with the `render_ui` tool; read the `a2ui` skill first (`/resources/skills/a2ui/SKILL.md`). The user can pin a surface to Home. A later `render_ui` call can update a surface in place, wherever it is in the conversation, and its pinned copies on Home change with it. That UI belongs to the conversation and the model; an extension's slot surfaces are separate, and a tap on one goes to the extension's `onAction`, not to a model turn.

## Pinned surfaces

`pidroid:surface`'s `update()` refreshes the data of surfaces pinned from a conversation; it cannot create or change their components. See [extensions.md](extensions.md#available-imports).

Approval cards are drawn by the app from the core's data, with a frame no extension can produce. An extension cannot draw or answer one.

## Testing

In the test sandbox `pidroid:extension` is the real module and `pidroid:ui` is a mock: `setSlot`, `updateSlot` and `ask` are `vi.fn`s. A test imports the extension object and calls its handlers, `extension.commands.plan.handler(args, ctx)` and `extension.onAction(action, ctx)`, with a stand-in context: `{ conversationId, ui: { input: vi.fn(...), notify: vi.fn() }, sendUserMessage: vi.fn(), memo: vi.fn(async (_name, candidate) => candidate) }`. It installs `extension.extension` where it needs a registry. A dialog stub that answers from a queue exercises the rerun rule's straight-line code without a Harness. `/resources/examples/extensions/plan-notes/test.ts` does this.
