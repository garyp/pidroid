# Decision: Custom A2UI components go in their own catalog, never injected into the shared one

**Status:** Accepted (2026-06-07)
**See also:** [`src/ui/a2ui/catalog.tsx`](../../../src/ui/a2ui/catalog.tsx), [`docs/agent/ui/reference.md`](../../agent/ui/reference.md) (component catalog), spec [`2026-06-07-a2ui-agent-docs-and-delivery-design.md`](../specs/2026-06-07-a2ui-agent-docs-and-delivery-design.md) (the `display_ui` work that prompted the catalog question)

## Context

A2UI organizes renderable components into **catalogs**. Established facts from the
A2UI v0.9 spec and guides:

- A catalog has a stable `catalogId` (PiDroid's is `urn:pidroid:catalog:v1`).
- **Catalogs are registered as whole units** — "you register entire catalogs with
  your client application, not individual components."
- **Selection is per-surface:** every `createSurface` message carries a
  `catalogId`; "each surface can use a different catalog." A client/renderer can
  hold **multiple catalogs at once** (PiDroid's `MessageProcessor` takes a
  `catalogs[]` list; agents advertise `supportedCatalogIds`). A surface's
  `catalogId` is fixed once created.
- The recommended way to add custom components is to **define your own catalog
  (your own `catalogId`) that includes the standard components alongside your
  custom ones** — *not* to modify or redefine the shared upstream Basic Catalog.

PiDroid already follows this for its one first-party custom component. In
`src/ui/a2ui/catalog.tsx` it **reads** upstream's `basicCatalog` (never mutating
it) and **composes a new, PiDroid-owned catalog**:

```ts
new Catalog(PIDROID_CATALOG_ID /* "urn:pidroid:catalog:v1" */,
            [...basicComponents, progressBarImpl],
            [...basicCatalog.functions.values()]);
```

So `urn:pidroid:catalog:v1` is a PiDroid-owned catalog that subsumes the standard
basic components plus the custom `ProgressBar`. This is the spec-aligned pattern
(the same shape CopilotKit's `includeBasicCatalog: true` produces).

The open question — raised while scoping the `display_ui` tool — is what to do as
*more* custom components appear, **especially components contributed by
third-party extensions**.

## Decision

1. **First-party PiDroid components** (like `ProgressBar`) are composed into
   PiDroid's own catalog, `urn:pidroid:catalog:v1`, by **reading** upstream's
   `basicCatalog` and building a new `Catalog`. We **never mutate** the shared
   `basicCatalog` object. (Already in place — keep doing this.)

2. **Third-party / extension-provided custom components are NOT injected** into
   `urn:pidroid:catalog:v1` (or into the shared `basicCatalog`). An extension that
   ships its own component(s) registers **its own catalog** with its own
   `catalogId`, and the surfaces it creates reference that catalog via
   `createSurface.catalogId`. Multiple catalogs coexist on the renderer; selection
   is per-surface.

3. The agent-facing `display_ui` tool targets **only** `urn:pidroid:catalog:v1`
   (the trusted, first-party set). It needs none of the multi-catalog machinery —
   this decision is about *future* extension-defined components, not `display_ui`.

## Why — security and boundary

The catalog is the **trust boundary**: the renderer only draws pre-approved
component types, which is what makes rendering agent- and extension-supplied UI
safe (data crosses the boundary, never code). If extensions could inject
components into the shared `urn:pidroid:catalog:v1`, one extension would silently
expand what **every** surface — including agent-generated and other extensions'
surfaces — is allowed to render. Per-catalog isolation with per-surface selection
keeps each component set scoped to the surfaces that opted into it, and keeps the
trusted first-party catalog fixed and auditable.

## Alternatives considered

- **Inject extension components into `urn:pidroid:catalog:v1`.** Rejected:
  collapses the trust boundary (above), couples unrelated extensions through one
  global namespace, and risks `catalogId` collisions / version skew. The whole
  catalog is what a surface trusts; it should not be mutable at runtime by
  arbitrary extensions.
- **Mutate the upstream `basicCatalog` in place.** Rejected outright: it is shared
  upstream state, and `catalog.tsx` already deliberately composes a *new* catalog
  rather than mutating it (with a drift-guard throw if a basic component is
  missing).
- **One ever-growing first-party catalog for everything.** Fine for first-party
  components, but does not generalize to untrusted/extension components for the
  security reasons above.

## Consequences

**Positive:**
- The trusted first-party catalog stays fixed and auditable; extension UI cannot
  widen it.
- Aligns with the A2UI spec's intended model (per-surface `catalogId`, whole-catalog
  registration), so PiDroid stays portable as the ecosystem evolves.

**Cost / not yet built:**
- PiDroid currently **hardcodes one catalog** and stamps `PIDROID_CATALOG_ID` on
  every surface (`createSurfaceMsg(surfaceId, catalogId, …)` is always passed the
  single ID). Honoring decision (2) for extension-provided components requires
  machinery that does not exist yet:
  - a **catalog registry** on the renderer that can hold more than one catalog and
    look surfaces up by `catalogId`;
  - a way for an extension to **register its catalog** (id + components +
    renderers) from the worker side and have the renderer receive it;
  - **per-surface `catalogId` selection** wired through the surface-creation path
    instead of the hardcoded constant.
- Until that lands, **extensions cannot define new component types** — they compose
  from `urn:pidroid:catalog:v1`. That limitation is acceptable for now (no current
  feature needs it) and is the trigger condition for building the above.

## Reversibility

Low cost to defer, moderate to adopt. Nothing here blocks the single-catalog
status quo; decision (2) only takes effect if/when we add extension-defined
components, at which point the registry + per-surface selection are built. No data
migration is involved — catalogs are runtime renderer state, not persisted.

## References

- [A2UI — Catalogs (concepts)](https://a2ui.org/concepts/catalogs/)
- [A2UI — Defining Your Own Catalog](https://a2ui.org/guides/defining-your-own-catalog/)
- [A2UI — Custom Components](https://a2ui.org/guides/custom-components/)
- [A2UI v0.9 extension specification](https://github.com/google/A2UI/blob/main/specification/v0_9/docs/a2ui_extension_specification.md)
- [A2UI with any agent framework (BYOC, `includeBasicCatalog`)](https://github.com/google/A2UI/blob/main/docs/guides/a2ui-with-any-agent-framework.md)
- PiDroid: `src/ui/a2ui/catalog.tsx`, `src/ui/a2ui/protocol.ts` (`PIDROID_CATALOG_ID`), `src/ui/a2ui/wire.ts` (`createSurfaceMsg`)
