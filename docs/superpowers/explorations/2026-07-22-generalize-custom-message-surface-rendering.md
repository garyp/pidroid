# Follow-up: generalize custom-MESSAGE rendering to the generic surface path

**Date:** 2026-07-22
**Status:** Follow-up (scheduled after the cache-miss C+B change lands)
**Motivation:** Remove the last place extensions need per-type core registration.

## Background

The cache-miss C change (`feat(a2ui): render custom entries (appendEntry) as A2UI surfaces when a factory is registered`) made **custom ENTRIES** (`pi.appendEntry`, non-LLM-context) render generically:

- The `custom_entry_appended` interceptor (`pi-rpc-server.ts`) checks `surfaceRuntime.hasRenderer(customType)` (generic — no type names), materializes a surface when a factory exists, and sets `hasSurface` on the event.
- `CustomMessage` renders `<A2uiSurfaceContainer>` whenever `hasSurface` is set (generic — no type names).

Result: an extension using `appendEntry` needs **zero** core code — it registers its widget factory in its own file (`pi.registerMessageRenderer(type, factory)`) and appends entries.

## The gap this follow-up closes

The **custom-MESSAGE** path (`pi.sendMessage` / `CustomMessageEntry`, used by `checklist`, `progress`, `imgtest`, `form`, `formatting`) still requires a **per-type registration in core** — `src/ui/renderers/builtins.tsx`:

```tsx
registerMessageRenderer("checklist", (_data, entryId) => <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />);
// … progress, imgtest, form, formatting — all identical
```

Every one of these is the *same generic mapping* (type → `A2uiSurfaceContainer`). They exist only because the custom-message path predates the `hasSurface` mechanism. Applying the same generic treatment lets `sendMessage`-based extensions drop their `builtins.tsx` lines too, so **no** extension needs core registration.

## Proposed change

1. In `installCustomMessageEntryInterceptor` (`pi-rpc-server.ts`), which already `materialize()`s a surface, add `hasSurface: surfaceRuntime.hasRenderer(customType)` to the `custom_message_appended` event (mirroring the custom-entry interceptor).
2. Thread `hasSurface` through `custom_message_appended` → `ChatView` → the `custom` `ChatEntry` (already done for entries) → `CustomMessage` (already renders `A2uiSurfaceContainer` when `hasSurface`).
3. Delete the five per-type registrations + the `A2uiSurfaceContainer`/`surfaceIdForEntry` imports from `builtins.tsx`. (Keep `builtins.tsx` only if any registration maps to a *non-surface* React renderer; today all five are surface containers, so the file may become empty and be removed — check `App.tsx`'s side-effect import of it.)

## The wrinkle (why this isn't a pure copy of C): resume/history

Unlike non-context custom **entries** (which are absent from `messagesFromHistory`, so they're live-only), custom **messages** DO participate in context and ARE reconstructed on resume:

- Worker: `materializeFromHistory` rebuilds custom-message surfaces from `getEntries()` (only `type === "custom_message"` entries today).
- Main: `messagesFromHistory` reconstructs them as `kind:"custom"` (`role === "custom"`), currently rendered via `getMessageRenderer(type)` → the `builtins.tsx` container.

If the per-type `builtins.tsx` lines are removed, the reconstructed-on-resume custom messages must still know to render a surface. The main thread has no direct view of worker-side factory registration, so `hasSurface` must be **reconstructed on resume**. Options:
- **(a)** In `messagesFromHistory`, set `hasSurface: true` for reconstructed custom messages whose type the worker reports as having a factory (needs the worker to include, e.g. in the `get_messages` result or a companion signal, which custom types are surface-backed).
- **(b)** Simpler: have `CustomMessage` default to `<A2uiSurfaceContainer>` for custom messages when no React renderer is registered AND `materializeFromHistory` guarantees a surface exists for the entry — accepting an empty container for a factory-less custom message on resume (verify none exist, or keep the `[custom]` fallback for those).

Pick the approach during implementation; (a) is the faithful mirror of the live `hasSurface` flag. Verify resume rendering for `checklist`/`progress`/`form` (their Android/e2e specs) after the change.

## Acceptance

- No `registerMessageRenderer(...)` per-type lines remain in core for surface-backed extensions.
- `checklist`/`progress`/`form`/`formatting` render identically live AND on resume (existing e2e/android specs green).
- Any factory-less custom message keeps a sensible fallback.

## Scope

Small-medium. One interceptor line + the resume-`hasSurface` reconstruction + deleting the `builtins.tsx` registrations, guarded by the existing a2ui e2e/android specs.

## Security note (custom-entry surface path)

The generic custom-entry surface mechanism introduces no new trust boundary: an
extension only gets a surface for a `customType` it *itself* registered a widget
factory for (factory-gated via `surfaceRuntime.hasRenderer`); the surface renders
through the fixed A2UI catalog (`Text` content is React-escaped — no HTML/script
injection); and extensions already run with full worker privileges, so the
worker-asserted, client-trusted `hasSurface` flag crosses no boundary (same-origin
worker). One thing to keep in mind as more extensions adopt this: `SurfaceRuntime.
materialize()` calls `widget.render(surface)` without a try/catch, so a factory
whose `render()` throws propagates up through the `appendCustomEntry` patch into the
extension's event handler (identical to the pre-existing custom-message path). Worth
a defensive try/catch if this becomes a broadly-used extension surface.
