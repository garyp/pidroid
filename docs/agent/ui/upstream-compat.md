# Upstream Pi UI compatibility

PiDroid is a **native mobile GUI**; upstream Pi's extension UI is **terminal (TUI)**
— built on `@earendil-works/pi-tui`, where everything is a `Component` that renders
`string[]` lines and consumes raw keystrokes. PiDroid does **not** run the pi-tui
component runtime. Instead it re-implements the *semantically portable* parts of
the extension UI surface on top of [A2UI](reference.md) and stubs/omits the
terminal-specific parts.

This page is the compatibility reference: what an upstream extension can expect to
work, what behaves differently, and what is absent. For the planned direction
(closing gaps, tool renderers, TUI patterns), see the design spec
[`2026-06-20-upstream-ui-compat-and-tui-patterns-design.md`](../../superpowers/specs/2026-06-20-upstream-ui-compat-and-tui-patterns-design.md).

Legend: ✅ supported, upstream-compatible shape · ⚠️ supported but **different
arguments/behavior** · 🚫 present but a no-op/safe-default stub · ❌ absent.

## The core model difference

| | Upstream Pi (TUI) | PiDroid |
|---|---|---|
| UI primitive | `Component { render(width): string[]; handleInput?(data); invalidate() }` | A2UI [`Surface`](reference.md#the-surface-protocol) + [`Widget`](reference.md#widget-and-slotwidget) |
| Factory signature | `(tui, theme, keybindings, done) => Component` | `(surface) => SlotWidget` / `(surface, done) => SlotWidget` |
| Renderer output | terminal lines (ANSI) | declarative catalog component tree |
| Input | raw key stream (`handleInput`) | touch → `Button` actions / input components |
| Theming | `theme.fg()/bg()` baked into strings | renderer-side (host CSS vars) |

The consequence runs through everything below: **scalar/string methods can match
upstream exactly; factory-based methods cannot**, because PiDroid factories receive
a `Surface`, not `(tui, theme)`, and return a `Widget`, not a terminal `Component`.

## `ctx.ui` — method by method

Upstream interface: `ExtensionUIContext`
([`dist/core/extensions/types.d.ts`](../../../node_modules/@earendil-works/pi-coding-agent/dist/core/extensions/types.d.ts) → `ExtensionUIContext`).
PiDroid impl: `piUIContext` in `src/agent/pi-rpc-server.ts`.

| `ctx.ui` method | Upstream signature | PiDroid | Notes |
|---|---|---|---|
| `select(title, options, opts?)` | `=> Promise<string \| undefined>` | ✅ | `opts` (`ExtensionUIDialogOptions`) ignored; native picker |
| `confirm(title, message, opts?)` | `=> Promise<boolean>` | ✅ | `opts` ignored |
| `input(title, placeholder?, opts?)` | `=> Promise<string \| undefined>` | ✅ | `opts` ignored |
| `notify(message, type?)` | `"info"\|"warning"\|"error"` | ✅ | native toast/snackbar |
| `setStatus(key, text?)` | footer status text | ✅ | rendered in PiDroid status area |
| `setTitle(title)` | terminal title | ✅ | session/app title |
| `setWidget(key, string[], opts?)` | string-array form | ✅ | string-array content is bridged to text |
| `setWidget(key, factory, opts?)` | `(tui, theme) => Component` | ⚠️ | PiDroid factory is `(surface) => SlotWidget`; upstream callback shape will not work |
| `setHeader(factory?)` | `(tui, theme) => Component` | ⚠️ | different factory shape |
| `setFooter(factory?)` | `(tui, theme, footerData) => Component` | ⚠️ | different factory shape; no `footerData` provider |
| `custom<T>(factory, opts?)` | `(tui, theme, keybindings, done) => Component` | ⚠️ | PiDroid factory is `(surface, done) => SlotWidget`; `overlayOptions` is `{width,maxHeight}` only (no anchors/margins/responsive) |
| `setWorkingMessage(message?)` | streaming loader text | ⚠️ | present; maps to PiDroid streaming status if at all |
| `setWorkingVisible(visible)` | toggle loader row | 🚫 | no-op |
| `setWorkingIndicator(options?)` | custom spinner frames | 🚫 | no-op (see design spec, Pattern 4b) |
| `setHiddenThinkingLabel(label?)` | thinking label | 🚫 | no-op |
| `onTerminalInput(handler)` | raw terminal input | 🚫 | no-op; returns unsubscribe. No raw key stream on mobile |
| `pasteToEditor(text)` | editor paste | 🚫 | no-op |
| `setEditorText(text)` / `getEditorText()` | editor text I/O | 🚫 | no-op / returns `""` |
| `editor(title, prefill?)` | multi-line editor | 🚫 | returns `undefined` |
| `addAutocompleteProvider(factory)` | input autocomplete | 🚫 | no-op |
| `setEditorComponent(factory?)` / `getEditorComponent()` | replace input editor | 🚫 | no-op (see Pattern 7) |
| `theme` (readonly) | `Theme` | ⚠️ | returns `{}`; TUI theme not applicable |
| `getAllThemes()` / `getTheme(name)` / `setTheme(theme)` | theme mgmt | 🚫 | `[]` / `undefined` / `{success:false}` |
| `getToolsExpanded()` / `setToolsExpanded(expanded)` | tool expand state | 🚫 | `false` / no-op |

`sendMessage` / `sendUserMessage` live on the **extension context / `pi`**, not
`ctx.ui`. Upstream `sendMessage` returns `Promise<void>` and takes
`options?: { triggerTurn?, deliverAs?: "steer"|"followUp"|"nextTurn" }`; check
`src/agent/pi-rpc-server.ts` for PiDroid's exact shape (PiDroid currently exposes a
`pi.sendMessage` and `pi.sendUserMessage`; verify the `options`/return parity when
relying on `triggerTurn`/`nextTurn`).

## `pi.registerMessageRenderer` — different by design

| | Upstream | PiDroid |
|---|---|---|
| Signature | `registerMessageRenderer<T>(customType, (message: CustomMessage<T>, options: MessageRenderOptions, theme: Theme) => Component \| undefined)` | `registerMessageRenderer(customType, (message: CustomMessageLite, surface: Surface) => Widget)` |
| Return | terminal `Component` | A2UI `Widget` (renders into the `surface`) |
| Render-time `options` | `{ expanded: boolean }` | **dropped** |
| `theme` | passed | **dropped** (renderer-side theming) |

This is the method the review flagged: PiDroid **shadows** an upstream
`ExtensionAPI` method with an incompatible signature (added `surface`, dropped
`options` + `theme`, changed the return type). An upstream renderer handed to
PiDroid's `registerMessageRenderer` will not type-check or run. In particular
`options.expanded` (re-render on expand/collapse) has **no PiDroid equivalent
today** — the gap and a fix are designed in the spec. The namespacing question
(`pi.a2ui.registerMessageRenderer` vs shadowing `pi.registerMessageRenderer`) is
also addressed there.

## Tool custom rendering (`renderCall` / `renderResult`)

**❌ Not supported.** Upstream `ToolDefinition` accepts `renderCall(args, theme,
ctx)` and `renderResult(result, { expanded, isPartial }, theme, ctx)` returning a
`Component`, plus `renderShell: "default" | "self"`. PiDroid ignores these — tool
calls/results render with PiDroid's built-in display. A surface-based equivalent is
designed in the spec.

## Coverage of `extensions.md#custom-ui`

| Upstream section | PiDroid |
|---|---|
| Dialogs (`confirm`/`select`/`input`/`notify`) | ✅ |
| Widgets / Status / Footer | ⚠️ partial — string widgets ✅, `setStatus` ✅; factory widgets/header/footer differ |
| Autocomplete Providers | ❌ |
| Custom Components (`ctx.ui.custom`) | ⚠️ different model (A2UI surface, not TUI Component) |
| Custom Editor (`setEditorComponent`) | ❌ |
| Message Rendering (`registerMessageRenderer`) | ⚠️ different signature (above) |
| Theme Colors | ❌ (renderer-side theming instead) |

## Coverage of `tui.md`

The pi-tui **`Component` runtime is not implemented** (no `render(width):string[]`
execution, no `handleInput` key stream, no `SelectList`/`SettingsList`/
`BorderedLoader`/`Editor`/`Markdown` components). What PiDroid offers instead is a
set of A2UI [widgets](reference.md#prebuilt-widgets). The TUI **common patterns**
map as follows (designs for the missing ones are in the spec):

| Upstream TUI pattern | PiDroid today |
|---|---|
| 1. Selection dialog (`SelectList`) | ⚠️ `ctx.ui.select` (simple); no rich list (descriptions/scroll/search) |
| 2. Async + cancel (`BorderedLoader`) | ❌ (have `ProgressWidget` display-only) |
| 3. Settings/toggles (`SettingsList`) | ❌ (have `FormWidget`) |
| 4. Persistent status (`setStatus`) | ✅ |
| 4b. Working indicator (`setWorkingIndicator`) | 🚫 no-op |
| 5. Widgets above/below editor (`setWidget`) | ✅ (string form) / ⚠️ (factory) |
| 6. Custom footer (`setFooter`) | ⚠️ different factory |
| 7. Custom editor (`setEditorComponent`) | ❌ (recommended out of scope) |

## See also

- [UI component reference](reference.md) — the A2UI catalog/builders/protocol
- [Displaying UI from an extension](extension-ui.md)
- Design spec: [upstream UI compat & TUI patterns](../../superpowers/specs/2026-06-20-upstream-ui-compat-and-tui-patterns-design.md)
