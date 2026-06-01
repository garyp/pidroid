/*
 * Task 1 spike findings (live-verified against @a2ui/react@0.10.0 + @a2ui/web_core@0.10.0):
 *
 * - MessageProcessor: new MessageProcessor(catalogs[], actionHandler?)
 *   - actionHandler is an optional ActionListener = (action: A2uiClientAction) => void
 *   - After construction, process messages via: processor.processMessages(messages: A2uiMessage[])
 *   - Surface lookup: processor.model.getSurface(id) — where model is a SurfaceGroupModel
 *   - Also available: processor.model.surfacesMap (ReadonlyMap<string, SurfaceModel<T>>)
 *   - No ingest() method — processMessages() is the only entry point
 *
 * - basicCatalog: exported from @a2ui/react/v0_9
 *   - basicCatalog.components is a ReadonlyMap<string, ReactComponentImplementation>
 *   - Access by type name: basicCatalog.components.get("Text"), basicCatalog.components.get("Button"), etc.
 *   - Phase 1 primitives confirmed present: Text, Row, Column, Button
 *
 * - Catalog constructor: new Catalog(id, components[]) — components is T[] (array, not Map)
 *   - Catalog.id: string (readable)
 *   - Catalog.components: ReadonlyMap<string, T> (readable, Map not array)
 *
 * - A2uiSurface props: surface={SurfaceModel<ReactComponentImplementation>}
 *   - Only ONE prop: `surface` — no separate model/catalog/onAction props
 *   - Action routing: attach a listener via surface.onAction.subscribe(handler) on the SurfaceModel
 *     OR pass actionHandler to the MessageProcessor constructor (global for all surfaces in the group)
 *   - The SurfaceGroupModel (processor.model) also has .onAction for group-level listening
 *
 * - onAction emits A2uiClientAction: { name, surfaceId, sourceComponentId, timestamp, context }
 *   - ALL 5 fields are present (confirmed by Zod schema: A2uiClientActionSchema is strict with all 5 required)
 *   - timestamp is ISO-8601 string (z.ZodString)
 *   - context is Record<string, any>
 *   - No assembly needed by the container — all fields are provided by the library
 *
 * - ChildList template: { componentId, path } — placed in the children prop of a container component
 *   - The template component (componentId) must also appear as a normal instance in the components array
 *   - Per-instance path resolution: element-RELATIVE ("id" resolves to the current item's "id" field)
 *     Absolute paths use a leading "/" ("/id" would be absolute from data model root)
 *     Research confirms element-relative paths (no leading "/") work within template instances
 *
 * - React 19 peer: CONFIRMED compatible (@a2ui/react peerDeps: react: ^18.0.0 || ^19.0.0)
 *
 * - Transitive peer note: @a2ui/markdown-it@0.0.4 (dep of @a2ui/react) wants @a2ui/web_core@^0.9.2
 *   but we install 0.10.0; npm overrides with a warning. This is internal @a2ui ecosystem churn
 *   and does NOT affect our usage — we never import @a2ui/markdown-it directly.
 *
 * - Adopt-the-renderer path: IN EFFECT. A2uiSurface + MessageProcessor + basicCatalog are all
 *   confirmed compatible. Task 7 uses the adopt-the-renderer path, not the thin-fallback path.
 */
import { A2UI_VERSION, type A2uiWireMessage, type ComponentNode } from "./protocol";

export function createSurfaceMsg(
  surfaceId: string,
  catalogId: string,
  options?: { sendDataModel?: boolean },
): A2uiWireMessage {
  return {
    version: A2UI_VERSION,
    createSurface: {
      surfaceId,
      catalogId,
      ...(options?.sendDataModel ? { sendDataModel: true } : {}),
    },
  };
}

export function updateComponentsMsg(surfaceId: string, components: ComponentNode[]): A2uiWireMessage {
  return { version: A2UI_VERSION, updateComponents: { surfaceId, components } };
}

export function updateDataModelMsg(surfaceId: string, path: string, value: unknown): A2uiWireMessage {
  return { version: A2UI_VERSION, updateDataModel: { surfaceId, path, value } };
}

export function deleteSurfaceMsg(surfaceId: string): A2uiWireMessage {
  return { version: A2UI_VERSION, deleteSurface: { surfaceId } };
}
