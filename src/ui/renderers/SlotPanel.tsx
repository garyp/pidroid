import { useSyncExternalStore } from "react";
import type { SurfaceSlot } from "../../pi-rpc/types";
import { slotSurfaceStore } from "../a2ui/slot-surface-store";
import { A2uiSurfaceContainer } from "./A2uiSurfaceContainer";

export function SlotPanel({ slot, className }: { slot: SurfaceSlot; className?: string }) {
  const surfaces = useSyncExternalStore(
    (listener) => slotSurfaceStore.subscribe(listener),
    () => slotSurfaceStore.getSurfacesForSlot(slot),
  );
  if (surfaces.length === 0) return null;
  return (
    <div className={className ?? `slot-panel slot-${slot}`}>
      {surfaces.map(({ key, surfaceId }) => (
        <A2uiSurfaceContainer key={key} surfaceId={surfaceId} />
      ))}
    </div>
  );
}

export function OverlayPanel() {
  const surfaces = useSyncExternalStore(
    (listener) => slotSurfaceStore.subscribe(listener),
    () => slotSurfaceStore.getSurfacesForSlot("overlay"),
  );
  if (surfaces.length === 0) return null;
  return (
    <div
      className="overlay-backdrop"
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 1000,
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        background: "rgba(0,0,0,0.5)",
      }}
    >
      {surfaces.map(({ key, surfaceId, options }) => (
        <div
          key={key}
          className="overlay-panel"
          style={{
            background: "var(--bg)",
            borderRadius: "8px",
            padding: "16px",
            maxWidth: options?.width ?? "480px",
            width: "100%",
            maxHeight: options?.maxHeight ?? "80vh",
            overflow: "auto",
          }}
        >
          <A2uiSurfaceContainer surfaceId={surfaceId} />
        </div>
      ))}
    </div>
  );
}
