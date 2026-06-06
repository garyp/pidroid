/**
 * A2uiSurfaceContainer — generic A2UI surface renderer.
 *
 * Subscribes to the SurfaceStore for a given surfaceId, folds all buffered
 * surface_op messages through a MessageProcessor (backed by pidroidCatalog),
 * and renders the surface via A2uiSurface. User-initiated actions are forwarded
 * to the worker via sendSurfaceAction (fire-and-forget).
 *
 * The MessageProcessor and action handler are re-created only when surfaceId
 * changes, not on every message arrival. The surface is looked up from
 * processor.model after each processMessages call.
 *
 * Incremental processing: the store accumulates messages (append-only). We
 * track how many messages each processor instance has already seen so we only
 * feed it new messages on each render — re-processing from the beginning would
 * cause `MessageProcessor` to throw "Surface already exists" on the second
 * `createSurface` message.
 */
import { useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { surfaceStore } from "../a2ui/surface-store";
import type { A2uiErrorMessage } from "../a2ui/protocol";
import { pidroidCatalog } from "../a2ui/catalog";
import { getRpcClientForRenderers } from "./rpc-client-holder";
// A2UI v0.9 renderer components (API confirmed in Task 1 spike — see src/ui/a2ui/wire.ts).
import { MessageProcessor } from "@a2ui/web_core/v0_9";
import { A2uiSurface } from "@a2ui/react/v0_9";
import type { A2uiMessage, ComponentApi } from "@a2ui/web_core/v0_9";

interface A2uiSurfaceContainerProps {
  surfaceId: string;
}

export function A2uiSurfaceContainer({ surfaceId }: A2uiSurfaceContainerProps) {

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

  // Track how many messages the current processor instance has already seen.
  // Reset to 0 whenever the processor is re-created (i.e. surfaceId changes).
  const processedCountRef = useRef(0);
  const prevProcessorRef = useRef<MessageProcessor<ComponentApi> | null>(null);
  if (prevProcessorRef.current !== processor) {
    prevProcessorRef.current = processor;
    processedCountRef.current = 0;
  }
  const isProcessingWorkerUpdateRef = useRef(false);

  // Feed only newly-arrived messages to the processor on each render.
  // useMemo with version in the deps re-runs this after each surface_op,
  // keeping the processor's internal model in sync with the store without
  // re-processing messages that have already been applied.
  const surface = useMemo(() => {
    const messages = surfaceStore.getMessages(surfaceId);
    const newMessages = messages.slice(processedCountRef.current);
    if (newMessages.length > 0) {
      // Cast: A2uiWireMessage is structurally identical to A2uiMessage from
      // @a2ui/web_core. The wire type is defined in protocol.ts with the same
      // shape; the cast is safe and avoids a hard dependency on the upstream
      // type in protocol.ts (which would couple our wire protocol to the library).
      isProcessingWorkerUpdateRef.current = true;
      try {
        processor.processMessages(newMessages as unknown as A2uiMessage[]);
      } finally {
        isProcessingWorkerUpdateRef.current = false;
      }
      processedCountRef.current = messages.length;
    }
    return processor.model.getSurface(surfaceId);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [surfaceId, version, processor]);

  const autoCommit = surfaceStore.getAutoCommit(surfaceId);
  const dataPaths = useMemo(
    () => (autoCommit ? surfaceStore.getDataPaths(surfaceId) : []),
    // Paths are fixed at createSurface time — widgets don't add new bindings after
    // initial creation. Excluding version avoids re-subscribing on every worker message.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [autoCommit, surfaceId],
  );

  useEffect(() => {
    if (!autoCommit || !surface || dataPaths.length === 0) return;

    const subscriptions = dataPaths.map((path) =>
      surface.dataModel.subscribe<unknown>(path, (value) => {
        if (isProcessingWorkerUpdateRef.current) return;
        const client = getRpcClientForRenderers();
        if (!client) return;
        client.sendSurfaceAction({
          name: "$autoCommit",
          surfaceId,
          sourceComponentId: "unknown",
          timestamp: new Date().toISOString(),
          context: { path, value },
        } as Parameters<typeof client.sendSurfaceAction>[0]);
      }),
    );

    return () => {
      for (const sub of subscriptions) sub.unsubscribe();
    };
  }, [autoCommit, surfaceId, surface, dataPaths]);

  useEffect(() => {
    if (!surface) return undefined;

    const sub = surface.onError.subscribe((error: unknown) => {
      const client = getRpcClientForRenderers();
      if (!client) return;
      client.sendSurfaceError(error as A2uiErrorMessage);
    });

    return () => {
      sub.unsubscribe();
    };
  }, [surface, surfaceId]);

  if (!surface) return null;

  const deleted = surfaceStore.isDeleted(surfaceId);

  // A2uiSurface takes a single `surface` prop (confirmed in Task 1 spike).
  // The action handler is wired via the MessageProcessor constructor above.
  // When soft-deleted, wrap in a relative-positioned container and overlay a
  // pointer-events shield so the last state stays visible but non-interactive.
  return (
    <div className="a2ui-surface-container" style={{ position: "relative" }}>
      <div style={deleted ? { pointerEvents: "none" } : undefined}>
        <A2uiSurface surface={surface} />
      </div>
      {deleted && (
        <div
          className="surface-deleted-shield"
          style={{
            position: "absolute",
            inset: 0,
            pointerEvents: "none",
            opacity: 0.7,
          }}
          aria-hidden="true"
        />
      )}
    </div>
  );
}
