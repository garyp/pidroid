# PiDroid extensions as objects (pid-jlvo)

Status: agreed. The owner chose A (wrap) on 2026-12-27; building it is pid-w3eh.

## 1. Goal

A PiDroid extension is a value. It is made by a define function that does nothing else, exported by the extension's
entry module, and registered by PiDroid's runtime. Loading a module has no side effects.

Decided by the owner (ticket pid-jlvo): a PiDroid define function returning a separate object; explicit registration
by the harness; top-level calls such as `registerCommand` go away; the old style gets no support, and installed
extensions written in it are refactored.

## 2. What is side effects or implicit today

| Today | Where |
|---|---|
| `registerCommand`, `onAction` take effect while the module loads | `runtime-js/src/pidroid/ui.ts` |
| Surfaces every conversation shows are set by a top-level `setSlot` (a built-in: `setStatusSegment`, called by `boot`) | `agent-docs/docs/extension-ui.md`, `builtins/status-line` |
| A model provider is any exported `Provider`, found by scanning the exports | `collectProviders`, `src/extensions.ts` |
| Computed permissions are an export named `permissions` | `src/computed-permissions.ts` |
| The extension is any export that looks like one | `src/extension-shape.js` |

Because handlers are registered by loading, Rust has to clear them (`forgetExtensionUi`) before it loads a new version.
A version that is then refused has already lost the old version's commands and tap handler.

Upstream (`@earendil-works/pi-durable` 1.12.0, the latest): `Extension` is a plain object with `name`, `namespace`,
`namespaces`, `tools`, `sections`, `hooks`, `wraps` and `tasks`; `defineExtension` returns its argument
(`dist/harness/define.d.ts`); the host calls `registry.install` (README "Extensions").

## 3. How the two objects relate

Both options add `pidroid:extension` with `definePiDroidExtension`, and both give the runtime one object holding the
Pi Durable extension and PiDroid's parts.

**A, wrap (the owner's hunch).** Everything is written in one call:

```typescript
import { definePiDroidExtension } from "pidroid:extension";

export default definePiDroidExtension({
  name: "plan-notes",
  tools: [],
  commands: { plan: { description: "Keep a plan above the composer", handler: plan } },
  onAction: tick,
});
```

The function takes PiDroid's own keys out and passes **the rest, unread,** to upstream's `defineExtension`. The result
is `{ extension, commands, onAction, slots, providers, permissions }`.

**B, pass in.**

```typescript
export default definePiDroidExtension({
  extension: defineExtension({ name: "plan-notes", tools: [] }),
  commands: { plan: { description: "Keep a plan above the composer", handler: plan } },
  onAction: tick,
});
```

| | A: wrap | B: pass in |
|---|---|---|
| Writing one | One call, one name | Two calls, one nested in the other |
| A new upstream field | Passes through, because the rest is spread | Nothing to do |
| Upstream later adds a field named like one of ours | A clash: we rename ours, and extensions using it change | No clash |
| Reusing an upstream-style extension or factory | `{ ...theirs, commands }` | `{ extension: theirs, commands }` |
| What the file shows | One PiDroid extension | Which parts are upstream and which are PiDroid's |

**Chosen: A** (owner, 2026-12-27). The usual cost of a wrapper, chasing upstream's fields, does not arise when the rest is passed
through. What is left is the risk of a name clash, which we check when we update Pi Durable (AGENTS.md, "Updating
one"). The type is `Extension & PiDroidParts`, so a clash of types fails the type check.

## 4. The design under A

### 4.1 Fields PiDroid adds

| Field | Replaces |
|---|---|
| `commands?: Record<string, CommandSpec>` | `registerCommand` |
| `onAction?: ActionHandler` | `onAction` |
| `slots?: { slot, key, surface, order? }[]`: surfaces every conversation shows, set at each load | top-level `setSlot` |
| `providers?: Provider[]` | scanning exports |
| `permissions?: Permissions` | `export const permissions` |

`setSlot`, `updateSlot` and `ask` stay in `pidroid:ui`: they are calls made while something runs.
`registerCommand` and `onAction` leave the module.

`package.json` stays as it is. Everything Rust reads before code runs stays there (`capabilities`, `declares`,
`secrets`, `providers`, `toolViews`, `askerName`, `renamedTools`), and the install card and capability checks rest on
it. `providers` and `permissions` on the object are checked against `pidroid.providers` and `pidroid.declares` as
today. A slot in `slots` passes the same checks and attribution as `setSlot`. No field is for built-ins only.

There is no start or stop field. The built-ins whose functions the harness calls (`prime`, `stop`, `changed`: skills,
prompt-templates, mcp-http, codemode, conversation-meta) are core. A lifecycle field waits until an extension needs
one.

### 4.2 Loading

- An entry's **default export** is the extension object; a plain Pi Durable extension is one with no PiDroid parts.
  With no default export, one exported plain extension is accepted, as today, so tool-only extensions keep working. A
  manifest may still list several entries; their objects are joined as today, and a command, provider or `onAction`
  given twice is refused.
- `installExtension` checks everything, then swaps in the Pi Durable extension, the handlers, the providers and the
  declarations together. A refused version leaves the old one whole. `forgetExtensionUi` and the handler maps filled
  at load go away.
- A call to `setSlot` at the top level of a module is refused with an error that names `slots`.
- A global slot surface the old version declared and the new one does not is removed.

### 4.3 Built-ins and core

Built-ins use the same function and object (owner decision 35), and `installBuiltin` takes it. `status-line` declares
its segment in `slots`, so `boot` stops naming it `status-line` stays an extension: it imports nothing internal, and
`openModelPicker` is a function of the app catalog that any slot surface may call. Task kinds and the extensions the runtime makes while running (MCP
servers) are core and stay plain Pi Durable extensions. Which built-ins are core is pid-a2ta's question; this design
does not depend on the answer. The module APIs that survey finds missing are separate tickets.

### 4.4 Test sandbox and agent docs

- `pidroid:extension` is real in the sandbox, not a mock. A test installs `MyExtension.extension` in its registry and
  can call `MyExtension.commands.plan.handler(args, ctx)` directly.
- `extensions.md`, `extension-ui.md` and the five examples move to the new shape in the same change. This is what lets
  the assistant rewrite an old extension offline.

### 4.5 Installed extensions on update

`INTERFACE_VERSION` goes up, so every installed extension is re-tested at the first start after the update, as for any
bundle update. A tool-only extension (a plain Pi Durable export) keeps working: upstream's own style is not the old
PiDroid style, and the data rule asks us not to break what we need not. This reads the owner's "no need for supporting the older style" as covering the
PiDroid parts; the owner was told of this reading on 2026-12-27 and can widen the break.

An extension that calls `registerCommand`, `onAction` or a top-level `setSlot`, or exports a `Provider` or
`permissions` by name, needs a rewrite. It is turned off, never loaded with those parts silently missing. The notice,
in the Inbox and on the extension's row in Settings, says: "<name> was written for an older PiDroid. Ask the assistant
to update it." Its files and versions are kept, so `edit_extension` can rewrite it. The release notes name the break.

Acceptance for the build: an old-style extension from the 2.4.0 fixture is turned off with the notice, the assistant
rewrites it offline from the bundled docs (owner decision 34), and it turns on again. A tool-only one stays on.

No stored format changes: tool stamps, grants, secrets and versions are as before. Runs waiting on an old version's
dialog end, as on any version change.

## 5. Out of scope

Changes to the manifest, to approvals, or to what any extension does; phases 11 to 19.

## 6. Amendments from the build (pid-w3eh)

These replace what the sections above say where they differ.

1. **§4.5, rewriting a turned-off extension.** `edit_extension` copies the active version. With none active, it copies
   the newest version turned off with the old-style sentence, unless another version of the extension has passed its
   tests on this PiDroid: then the extension is off by the user's choice, and it is refused as before.
2. **§4.1, `registerCommand` and `onAction`.** Both stay as export names of `pidroid:ui` that only throw, and are gone
   from its types and docs. Deleting them would let `import * as ui` with an optional call load an extension with parts
   silently missing.
3. **§4.5, what triggers the re-test.** The API stamp (the bundled versions and the import-map hash), not
   `INTERFACE_VERSION`. Adding `pidroid:extension` changes the map, so every installed version is re-tested.
4. **§3, the types.** `Extension & PiDroidParts` is the type of the function's argument. Its result is the wrapper
   object, `{ extension, ...parts }`.
5. **§4.2, declared slots.** They are set through a host function, `ui_slots_declare`, all or nothing and before the
   registry changes, because Rust checks the surfaces and a refused version must leave its predecessor whole.
6. **§4.5, the 2.4.0 fixture.** A release data-dir fixture is captured from released code and installs only `greeter`,
   so the 2.4.0 sources of one extension per old form are a fixture of their own,
   `core/pidroid-core/tests/fixtures/ext/oldstyle-2.4.0/`.
7. **§4.5, what the user sees.** A collapsed Settings row of such an extension says "Off · needs an update". Its Inbox
   notice is one per extension, and is dismissed when a version of it is turned on or the extension is deleted. The
   card of a version proposed while the extension is off diffs the source against the newest installed version and says
   so; what it declares is still listed as new.
