/**
 * A2uiSurfaceContainer — generic A2UI surface renderer.
 *
 * Subscribes to the SurfaceStore for a given entryId, folds all buffered
 * surface_op messages through a MessageProcessor (backed by pidroidCatalog),
 * and renders the surface via A2uiSurface. User-initiated actions are forwarded
 * to the worker via sendSurfaceAction (fire-and-forget).
 *
 * The MessageProcessor and action handler are re-created only when surfaceId
 * changes, not on every message arrival. The surface is looked up from
 * processor.model after each processMessages call.
 */
import { useMemo, useSyncExternalStore } from "react";
import { surfaceStore } from "../a2ui/surface-store";
import { surfaceIdForEntry } from "../a2ui/protocol";
import { pidroidCatalog } from "../a2ui/catalog";
import { getRpcClientForRenderers } from "./rpc-client-holder";
// A2UI v0.9 renderer components (API confirmed in Task 1 spike — see src/ui/a2ui/wire.ts).
import { MessageProcessor } from "@a2ui/web_core/v0_9";
import { A2uiSurface } from "@a2ui/react/v0_9";
import type { A2uiMessage } from "@a2ui/web_core/v0_9";

interface A2uiSurfaceContainerProps {
  entryId: string;
}

export function A2uiSurfaceContainer({ entryId }: A2uiSurfaceContainerProps) {
  const surfaceId = surfaceIdForEntry(entryId);

  // Re-subscribe whenever surfaceId changes; useSyncExternalStore ties React
  // renders to the store's version counter so the component re-renders on
  // every surface_op event for this surface.
  const version = useSyncExternalStore(
    (onChange) => surfaceStore.subscribe(surfaceId, onChange),
    () => surfaceStore.getVersion(surfaceId),
  );

  // The MessageProcessor (and its action handler) are stable across renders for
  // a given surfaceId. We re-create only when surfaceId changes (dependency on
  // surfaceId, not on version).
  const processor = useMemo(() => {
    return new MessageProcessor([pidroidCatalog], (action) => {
      const client = getRpcClientForRenderers();
      if (client) {
        // A2uiClientAction is structurally identical to A2uiActionMessage;
        // cast is safe — all 5 required fields are present per Task 1 spike.
        client.sendSurfaceAction(action as Parameters<typeof client.sendSurfaceAction>[0]);
      }
    });
  }, [surfaceId]);

  // Process all buffered messages whenever the version bumps. useMemo with
  // version in the deps re-runs this after each surface_op, keeping the
  // processor's internal model in sync with the store.
  const surface = useMemo(() => {
    const messages = surfaceStore.getMessages(surfaceId);
    // Cast: A2uiWireMessage is structurally identical to A2uiMessage from
    // @a2ui/web_core. The wire type is defined in protocol.ts with the same
    // shape; the cast is safe and avoids a hard dependency on the upstream
    // type in protocol.ts (which would couple our wire protocol to the library).
    processor.processMessages(messages as unknown as A2uiMessage[]);
    return processor.model.getSurface(surfaceId);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [surfaceId, version, processor]);

  if (!surface) return null;

  // A2uiSurface takes a single `surface` prop (confirmed in Task 1 spike).
  // The action handler is wired via the MessageProcessor constructor above.
  return <A2uiSurface surface={surface} />;
}
