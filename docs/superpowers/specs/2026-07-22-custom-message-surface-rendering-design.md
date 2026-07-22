# Generalize custom-MESSAGE rendering to the generic surface path

**Date:** 2026-07-22
**Status:** Approved design — ready for implementation plan
**Predecessor:** The "C" change in PR #70 (`feat(a2ui): render custom entries
(appendEntry) as A2UI surfaces when a factory is registered`), now merged to
`main`.
**Exploration:** [`docs/superpowers/explorations/2026-07-22-generalize-custom-message-surface-rendering.md`](../explorations/2026-07-22-generalize-custom-message-surface-rendering.md)

## Goal

Make `sendMessage`-based custom **messages** render their A2UI surface through
the same generic, factory-gated `hasSurface` mechanism that custom **entries**
already use — so an extension that uses `pi.sendMessage` needs **zero** per-type
registration in core. This deletes the five hand-maintained registrations in
`src/ui/renderers/builtins.tsx`.

## Background: the two paths today

A custom message (`pi.sendMessage` / `appendCustomMessageEntry`, in-LLM-context)
currently renders its A2UI surface via a **per-type registration in core**
(`src/ui/renderers/builtins.tsx`):

```tsx
registerMessageRenderer("checklist", (_data, entryId) =>
  <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />);
// … progress, imgtest, form, formatting — all identical
```

`CustomMessage` picks that up through `getMessageRenderer(type)`. This is needed
on **both** render paths:

- **Live:** `installCustomMessageEntryInterceptor` (`pi-rpc-server.ts`) sends a
  `custom_message_appended` event with **no** `hasSurface`; `ChatView` pushes a
  `kind:"custom"` entry with no `hasSurface`; `CustomMessage` falls through to
  `getMessageRenderer` → the `builtins.tsx` container.
- **Resume:** `messagesFromHistory` (`ChatView.tsx`) reconstructs each
  `role:"custom"` history message as a `kind:"custom"` entry with **no**
  `hasSurface`; same `getMessageRenderer` fallthrough.

By contrast, custom **entries** (the "C" change) already thread a
worker-computed `hasSurface` flag through to `CustomMessage`, which renders
`<A2uiSurfaceContainer>` directly when the flag is set.

## The key simplification

`SurfaceRuntime.materialize()` **already factory-gates** surface creation, on
both the live and resume paths:

```ts
// src/agent/widgets/surface-runtime.ts
materialize(message: CustomMessageLite): void {
  if (message.display === false) return;
  const factory = this.factories.get(message.customType);
  if (!factory) return;            // ← factory gate, already present
  …
}
```

So a surface exists for a display custom message **iff** a widget factory is
registered — i.e. `hasSurface` is exactly `surfaceRuntime.hasRenderer(customType)`,
the same value the entry path already computes. **Nothing about surface creation
changes.** The only gap is that the message paths never *report* that flag to the
main thread. Closing that gap is the whole change.

This also dissolves the "resume wrinkle" the exploration doc flagged: because
`materializeFromHistory` runs `syncRenderers()` and factory-gates identically,
the worker knows `hasSurface` at resume time and can report it — the main thread
never has to guess.

## Design

Mirror the entry path's `hasSurface` mechanism onto the message path, on both
live and resume, then delete the core registrations.

### 1. Live path — annotate `custom_message_appended`

In `installCustomMessageEntryInterceptor` (`src/agent/pi-rpc-server.ts`):

- Call `syncRenderers()` **before** computing the flag (so a factory registered
  by the same extension is visible), then compute
  `hasSurface = surfaceRuntime.hasRenderer(customType)`.
- Add `hasSurface` to the emitted `custom_message_appended` event.

Surface materialization stays exactly as-is (already factory-gated on
`display !== false`).

### 2. Resume path — annotate in `get_messages`

`get_messages` (`pi-rpc-server.ts`) already walks the `display:true`
custom-message entries to annotate each with its real `entryId` (so
`A2uiSurfaceContainer` can compute the matching `surfaceId` after reload). In
that **same loop**, add `hasSurface = surfaceRuntime.hasRenderer(customType)` to
each annotated custom message. Renderers are already synced by this point
(`materializeFromHistory` ran at boot / session switch).

### 3. Wire type

`src/pi-rpc/types.ts`: add `hasSurface?: boolean` to the `custom_message_appended`
event member (mirroring the existing `custom_entry_appended` member). The
`get_messages` result already returns raw context messages; the annotated
`hasSurface` rides along on each `role:"custom"` message object (like the
existing `id` annotation) — no separate typed field is required beyond what
`messagesFromHistory` reads defensively.

### 4. Main-thread threading

- `ChatView.tsx` `custom_message_appended` handler: set
  `hasSurface: event.hasSurface` on the pushed `kind:"custom"` entry (currently
  it sets none).
- `ChatView.tsx` `messagesFromHistory`: read `msg["hasSurface"]` onto the
  reconstructed `kind:"custom"` entry.
- `MessageList.tsx`: the `custom` `ChatEntry` union member already carries
  `hasSurface?: boolean` and passes it to `CustomMessage` (added in "C"). Confirm
  the message path populates it; no new prop plumbing expected.
- `CustomMessage.tsx`: **unchanged** — it already renders `<A2uiSurfaceContainer>`
  when `hasSurface` is set, else `getMessageRenderer` → `[custom: type]` fallback.

### 5. Delete core registrations

- Remove the five `registerMessageRenderer(...)` calls in
  `src/ui/renderers/builtins.tsx`. All five map to `<A2uiSurfaceContainer>`, so
  the file becomes empty → **delete the file** and its side-effect import in
  `src/App.tsx`.
- **Keep** `src/ui/message-renderer-registry.ts` and the `getMessageRenderer`
  branch in `CustomMessage` — that is the extension point for hypothetical
  *main-thread React* custom renderers and the path to the `[custom: type]`
  fallback for factory-less types. Only the surface-container registrations go.

## What does NOT change

- Surface creation / `materialize` / `materializeFromHistory` logic.
- `CustomMessage.tsx` rendering logic.
- `imgtest` stays in scope (loses its `builtins` line, gains `hasSurface` like
  the others); its separate "remove test scaffolding" TODO is untouched.
- Factory-less custom messages keep the `[custom: type]` fallback (their
  `hasSurface` is `false`, exactly as today via the absent `getMessageRenderer`).

## Rejected alternative (resume flag source)

Have the main thread infer "a surface exists" by querying the `SurfaceStore`
instead of the worker reporting `hasSurface`. Rejected: more moving parts,
plus ordering/race risk between surface-op delivery and `messagesFromHistory`.
The worker-reports-the-flag approach is the faithful mirror of the live flag and
matches the already-present `entryId` annotation.

## Testing (three-layer policy + journey)

1. **Unit (vitest):**
   - `tests/messages-from-history.test.ts`: a `role:"custom"` history message
     carrying `hasSurface: true` reconstructs to a `kind:"custom"` entry with
     `hasSurface: true`; absent/false → fallback.
   - `custom_message_appended` handler: event with `hasSurface: true` pushes an
     entry with `hasSurface: true` (extend the existing ChatView reducer tests or
     add a focused one).
   - A worker-side check that the `custom_message_appended` event and the
     `get_messages` annotation carry `hasSurface = hasRenderer(customType)`
     (true for a registered factory, false otherwise).
2. **E2E / journey (Playwright):** the existing `checklist` / `form` / `progress`
   specs must stay green **and** render correctly after a reload/resume — the
   surface must survive a component remount driven off reconstructed history.
   This resume assertion is the acceptance criterion; add it where a spec does
   not already reload.
3. **Android (emulator):** re-run one A2UI custom-message spec on-device to
   exercise the new `hasSurface` wire field through real Tauri IPC / MessagePort
   / WebView (`src/agent/**` and the wire type are touched — mandatory per
   AGENTS.md).

## Acceptance

- No per-type `registerMessageRenderer(...)` lines remain in core for
  surface-backed extensions; `builtins.tsx` is deleted.
- `checklist` / `progress` / `imgtest` / `form` / `formatting` render identically
  **live and on resume** (existing e2e/android specs green, plus the resume
  assertion).
- A factory-less custom message still shows the `[custom: type]` fallback.
- Unit + e2e + one Android spec green.

## Scope

Small–medium. One interceptor annotation + one `get_messages` annotation + the
wire field + two `ChatView` read sites + deleting `builtins.tsx` and its import,
guarded by the existing a2ui e2e/android specs plus a resume assertion.
