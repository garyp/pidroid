export const PIDROID_CATALOG_ID = "urn:pidroid:catalog:v1";
export const A2UI_VERSION = "v0.9" as const;

/**
 * Deterministic surface id for an in-chat anchor entry. The worker derives it
 * when it materializes the surface; the main thread derives the same id from
 * the anchor custom message's entryId.
 */
export function surfaceIdForEntry(entryId: string): string {
  return `surface-${entryId}`;
}

/** A JSON-Pointer data binding placed where a literal value would go. */
export interface DataBinding {
  path: string;
}
export const bind = (path: string): DataBinding => ({ path });

/**
 * A flat A2UI v0.9 component instance: { id, component, ...props }. The discriminator
 * and props are siblings (NOT a componentProperties wrapper). Children are referenced
 * by id via a ChildList.
 */
export interface ComponentNode {
  id: string;
  component: string;
  [prop: string]: unknown;
}

/** A2UI v0.9 server→client wire message. Exactly one op key is set. */
export interface A2uiWireMessage {
  version: typeof A2UI_VERSION;
  createSurface?: { surfaceId: string; catalogId: string; sendDataModel?: boolean };
  updateComponents?: { surfaceId: string; components: ComponentNode[] };
  updateDataModel?: { surfaceId: string; path?: string; value?: unknown };
  deleteSurface?: { surfaceId: string };
}

/** A2UI v0.9 client→server action message. Shape verified live in Task 1. */
export interface A2uiActionMessage {
  name: string;
  surfaceId: string;
  sourceComponentId: string;
  timestamp: string;
  context: Record<string, unknown>;
}

/**
 * A2UI client-to-server error message (C→S).
 * Fired by the renderer when a function call in a check condition fails
 * (EXPRESSION_ERROR) or, in future A2UI versions, when a checks rule fails
 * validation (VALIDATION_FAILED). Per Decision D2: handled framework-level
 * only — logs loudly but does not tear down the session or call widget.onError.
 * Shape confirmed against A2UI v0.9 client-to-server schema.
 */
export interface A2uiErrorMessage {
  code: string;
  surfaceId: string;
  message: string;
  path?: string;
  expression?: string;
  details?: unknown;
}
