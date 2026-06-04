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

export function surfaceIdForSlot(slot: SurfaceSlot, key: string): string {
  return `slot:${slot}:${key}`;
}

export class SlotRuntime {
  private readonly entries = new Map<string, { surface: Surface; widget: SlotWidget }>();
  private currentTheme: Theme = DEFAULT_THEME;

  constructor(
    private readonly emitOp: EmitSink,
    private readonly emitClaim: (slot: SurfaceSlot, key: string, surfaceId: string) => void,
    private readonly emitRelease: (slot: SurfaceSlot, key: string) => void,
  ) {}

  setTheme(theme: Theme): void {
    this.currentTheme = theme;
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
    this.entries.set(mapKey, { surface, widget });
    this.emitClaim(slot, key, surfaceId);
  }

  custom<T>(factory: OverlayFactory<T>): Promise<T> {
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
      this.entries.set(mapKey, { surface, widget });
      this.emitClaim(slot, key, surfaceId);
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
    for (const [mapKey, { widget }] of this.entries) {
      widget.dispose?.();
      const colonIdx = mapKey.indexOf(":");
      const slot = mapKey.slice(0, colonIdx) as SurfaceSlot;
      const key = mapKey.slice(colonIdx + 1);
      this.emitRelease(slot, key);
    }
    this.entries.clear();
  }
}
