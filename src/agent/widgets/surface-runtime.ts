import { Surface, type EmitSink } from "./surface";
import { surfaceIdForEntry, type A2uiActionMessage, type A2uiErrorMessage } from "../../ui/a2ui/protocol";
import type { CustomMessageLite, MessageRendererFactory, Widget } from "./widget";
import type { Theme } from "./slot-runtime";

const DEFAULT_THEME: Theme = { colorScheme: "dark" as const };

export class SurfaceRuntime {
  private readonly factories = new Map<string, MessageRendererFactory>();
  private readonly widgets = new Map<string, Widget>();
  private readonly surfaces = new Map<string, Surface>();
  private readonly customTypes = new Map<string, string>();
  private currentTheme: Theme = DEFAULT_THEME;

  constructor(private readonly emit: EmitSink) {}

  setTheme(theme: Theme): void {
    this.currentTheme = theme;
  }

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
    const widget = factory(message, surface, this.currentTheme);
    this.surfaces.set(surfaceId, surface);
    this.widgets.set(surfaceId, widget);
    this.customTypes.set(surfaceId, message.customType);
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

  /**
   * Handles a renderer-side A2UI error (typically EXPRESSION_ERROR from a
   * malformed check condition function call).
   * Per Decision D2: framework-level only — logs loudly, does NOT call any
   * widget method, does NOT tear down the session.
   */
  dispatchError(error: A2uiErrorMessage): void {
    const customType = this.customTypes.get(error.surfaceId) ?? "unknown";
    const detail = error.expression != null
      ? `expression='${error.expression}'`
      : error.path != null
        ? `path='${error.path}'`
        : "";
    const detailPart = detail ? ` ${detail}` : "";
    console.error(
      `[a2ui] ${error.code} — extension='${customType}' surfaceId='${error.surfaceId}'${detailPart} message='${error.message}'`,
    );
  }

  reset(): void {
    this.widgets.clear();
    this.surfaces.clear();
    this.customTypes.clear();
  }
}
