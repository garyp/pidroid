# Decision: Dependence on pi-coding-agent Internal Dist Paths

Date: 2026-05-19
Status: Active (upstream PR needed)

## Context

`@earendil-works/pi-coding-agent`'s `package.json` `exports` map does not include two
internal paths that PiDroid's worker bundle requires at runtime. We import them
directly from `dist/` via Vite aliases and `@ts-ignore` comments.

## The Two Internal Paths

### 1. `dist/core/extensions/loader.js` — `loadExtensionFromFactory`

**Used in:** `src/agent/opfs-resource-loader.ts`

**Purpose:** Evaluates a CommonJS extension factory function and registers the
resulting extension with a shared `ExtensionRuntime`. PiDroid evaluates extension
JS bundles from OPFS with a minimal CJS shim and passes the factory directly to
this function, bypassing the jiti-based file loading that only works in Node.js.

Without this path: extension loading breaks entirely. The agent starts without any
user-installed extensions; no extension slash commands are available.

### 2. `dist/modes/interactive/theme/theme.js` — `loadThemeFromPath`

**Used in:** `src/agent/opfs-resource-loader.ts`

**Purpose:** Reads a theme JSON file (via node:fs — redirected to our OPFS stub
at bundle time) and constructs a `Theme` class instance for registration with the
agent runtime. Consumed by `getThemes()` to load user themes from
`/resources/themes/*.json` in OPFS.

Without this path: `getThemes()` cannot construct `Theme` instances, so user-installed
themes cannot be loaded. Falls back to empty themes (the agent uses its built-in
default theme).

## Upstream Action Needed

An upstream PR should be filed against `@earendil-works/pi-coding-agent` to add
both paths to the `exports` map so consumers don't need deep `dist/` imports:

```json
{
  "exports": {
    "./core/extensions/loader": "./dist/core/extensions/loader.js",
    "./modes/interactive/theme/theme": "./dist/modes/interactive/theme/theme.js"
  }
}
```

File this PR when there is a reasonable moment (e.g. the next package release cycle).

## Risk

If the upstream package is updated and these internal paths change or are removed:

- **Extension loading** breaks silently — extensions are not loaded, the agent
  starts without them. The `extension_error` Pi RPC events (surfaced in
  DiagnosticsView) would indicate the failure.
- **Theme loading** degrades gracefully — `getThemes()` catches errors per-file
  and emits `ResourceDiagnostic` entries; the agent falls back to the default theme.

The `@ts-ignore` comments and the documented Vite alias approach
(`docs/superpowers/decisions/2026-05-17-bash-on-android-via-jspi.md`) already
acknowledge this pattern for similar internal imports in this project.
