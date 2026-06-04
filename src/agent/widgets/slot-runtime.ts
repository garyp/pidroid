import type { A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { SurfaceSlot } from "../../pi-rpc/types";
import type { EmitSink } from "./surface";
import { Surface } from "./surface";

export interface Theme {
  colorScheme: "dark" | "light";
}

const DEFAULT_THEME: Theme = { colorScheme: "dark" };

export interface SlotWidget {
  onAction?(action: A2uiActionMessage): void;
  dispose?(): void;
}

export type WidgetFactory = (surface: Surface, theme: Theme) => SlotWidget;
export type OverlayFactory<T> = (surface: Surface, theme: Theme, done: (result: T) => void) => SlotWidget;

export interface OverlayOptions {
  /** CSS width value, e.g. "400px" or "90vw". Defaults to "480px". */
  width?: string;
  /** CSS max-height value, e.g. "70vh". Defaults to "80vh". */
  maxHeight?: string;
}

export function surfaceIdForSlot(slot: SurfaceSlot, key: string): string {
  return `slot:${slot}:${key}`;
}

export class SlotRuntime {
  private readonly entries = new Map<string, {
    surface: Surface;
    widget: SlotWidget;
    slot: SurfaceSlot;
    key: string;
    /** Present for non-overlay slots only. Overlay entries use custom() which
     *  captures a one-shot done() in the factory closure; storing it here would
     *  allow re-invocation on setTheme(), which must not happen. */
    factory?: WidgetFactory;
  }>();
  private currentTheme: Theme = DEFAULT_THEME;

  constructor(
    private readonly emitOp: EmitSink,
    private readonly emitClaim: (slot: SurfaceSlot, key: string, surfaceId: string, options?: OverlayOptions) => void,
    private readonly emitRelease: (slot: SurfaceSlot, key: string) => void,
  ) {}

  setTheme(theme: Theme): void {
    this.currentTheme = theme;
    // Re-create all active slot widgets with the new theme.
    // Snapshot entries before iteration because setSlot mutates the map.
    // Skip overlay entries — overlays are short-lived and their factory
    // closures already captured the done() callback; re-creation would
    // invoke a synthetic factory that returns the already-disposed widget.
    const toRecreate = [...this.entries.values()].filter(
      (e): e is typeof e & { factory: WidgetFactory } => e.slot !== "overlay" && e.factory !== undefined,
    );
    for (const { slot, key, factory } of toRecreate) {
      this.setSlot(slot, key, factory);
    }
  }

  setSlot(slot: SurfaceSlot, key: string, factory: WidgetFactory | undefined): void {
    const mapKey = `${slot}:${key}`;
    const existing = this.entries.get(mapKey);
    if (existing) {
      existing.widget.dispose?.();
      this.entries.delete(mapKey);
      this.emitRelease(slot, key);
    }
    if (factory === undefined) return;
    const surfaceId = surfaceIdForSlot(slot, key);
    const surface = new Surface(surfaceId, this.emitOp);
    const widget = factory(surface, this.currentTheme);
    this.entries.set(mapKey, { surface, widget, factory, slot, key });
    this.emitClaim(slot, key, surfaceId);
  }

  custom<T>(factory: OverlayFactory<T>, options?: OverlayOptions): Promise<T> {
    return new Promise<T>((resolve) => {
      const slot: SurfaceSlot = "overlay";
      const key = crypto.randomUUID();
      const mapKey = `${slot}:${key}`;
      const surfaceId = surfaceIdForSlot(slot, key);
      const surface = new Surface(surfaceId, this.emitOp);
      const done = (result: T): void => {
        const entry = this.entries.get(mapKey);
        if (entry) {
          entry.widget.dispose?.();
          this.entries.delete(mapKey);
          this.emitRelease(slot, key);
        }
        resolve(result);
      };
      const widget = factory(surface, this.currentTheme, done);
      this.entries.set(mapKey, { surface, widget, slot, key });
      this.emitClaim(slot, key, surfaceId, options);
    });
  }

  dispatchAction(action: A2uiActionMessage): boolean {
    for (const [, { surface, widget }] of this.entries) {
      if (surface.surfaceId === action.surfaceId) {
        try {
          widget.onAction?.(action);
        } catch (err) {
          console.error(`[a2ui] SlotRuntime widget.onAction threw for surfaceId '${action.surfaceId}':`, err);
        }
        return true;
      }
    }
    return false;
  }

  reset(): void {
    for (const { widget, slot, key } of this.entries.values()) {
      widget.dispose?.();
      this.emitRelease(slot, key);
    }
    this.entries.clear();
  }
}
