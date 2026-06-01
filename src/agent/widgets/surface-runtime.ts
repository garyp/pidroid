import { Surface, type EmitSink } from "./surface";
import { surfaceIdForEntry, type A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { CustomMessageLite, MessageRendererFactory, Widget } from "./widget";

export class SurfaceRuntime {
  private readonly factories = new Map<string, MessageRendererFactory>();
  private readonly widgets = new Map<string, Widget>();
  private readonly surfaces = new Map<string, Surface>();

  constructor(private readonly emit: EmitSink) {}

  registerRenderer(customType: string, factory: MessageRendererFactory): void {
    if (this.factories.has(customType)) {
      console.warn(
        `[a2ui] customType '${customType}' re-registered; replacing previous factory (last-write-wins).`,
      );
    }
    this.factories.set(customType, factory);
  }

  hasRenderer(customType: string): boolean {
    return this.factories.has(customType);
  }

  materialize(message: CustomMessageLite): void {
    if (message.display === false) return;
    const factory = this.factories.get(message.customType);
    if (!factory) return;

    const surfaceId = surfaceIdForEntry(message.entryId);
    if (this.widgets.has(surfaceId)) return;

    const surface = new Surface(surfaceId, this.emit);
    const widget = factory(message, surface);
    this.surfaces.set(surfaceId, surface);
    this.widgets.set(surfaceId, widget);
    widget.render(surface);
  }

  materializeAll(messages: CustomMessageLite[]): void {
    for (const m of messages) this.materialize(m);
  }

  dispatchAction(action: A2uiActionMessage): void {
    const widget = this.widgets.get(action.surfaceId);
    if (!widget) {
      console.warn(`[a2ui] no widget for surfaceId '${action.surfaceId}'; dropping action '${action.name}'.`);
      return;
    }
    try {
      widget.onAction(action);
    } catch (err) {
      console.error(`[a2ui] widget.onAction threw for surfaceId '${action.surfaceId}':`, err);
    }
  }

  reset(): void {
    this.widgets.clear();
    this.surfaces.clear();
  }
}
