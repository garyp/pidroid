/**
 * PiDroidExtensionAPI — the upstream `ExtensionAPI` augmented with the surface
 * PiDroid actually injects for extensions (see `wrapPiForExtension` in
 * ../extension-host.ts). One shared cast target so renderer extensions don't
 * each re-declare a local `PiDroid*Ext` interface.
 *
 * WHY A CAST IS NEEDED: upstream types `registerMessageRenderer<T>(customType,
 * renderer: MessageRenderer<T>)` where `MessageRenderer` is a terminal-oriented
 * `(message, options, theme) => Component` renderer. PiDroid's runtime instead
 * expects a **widget factory** `(message, surface) => Widget`, and adds a
 * `pi.ui` toolkit that upstream has no type for. Extensions therefore
 * `pi as unknown as PiDroidExtensionAPI` to reach these shapes.
 *
 * The overrides below change only what PiDroid's runtime actually changes:
 * `registerMessageRenderer` (widget-factory shape), `registerCommand` (only the
 * handler's `ctx` is swapped to the slot-augmented PiDroidCommandContext),
 * `sendMessage` (PiDroid's narrowed shape), and the added `ui` toolkit.
 * `appendEntry`, `on`, etc. are inherited unchanged.
 *
 * Usage: `const piX = pi as unknown as PiDroidExtensionAPI;`
 */
import type {
  ExtensionAPI,
  ExtensionCommandContext,
  ExtensionUIContext,
  RegisteredCommand,
} from "@earendil-works/pi-coding-agent";
import type { Widget, CustomMessageLite } from "./widget";
import type { Surface } from "./surface";
import type { WidgetFactory, OverlayFactory, OverlayOptions } from "./slot-runtime";

/**
 * The PiDroid-specific members of `pi.ui` that extensions consume. The runtime
 * `pi.ui` (extension-host.ts) also carries the A2UI tree builders (Text, Row,
 * …), but bundled extensions import those directly from ./widgets/tree, so only
 * the session-history/compaction helpers are typed here.
 */
export interface PiDroidExtensionUi {
  /** Live session history (custom message/entry snapshots) for renderer reconstruction. */
  history(): unknown[];
  /** Mark a custom type compactable so superseded display:false snapshots are pruned at boot. */
  registerCompactableType<T>(customType: string, keyFn: (details: T) => string): void;
}

/**
 * PiDroid's slot API, added at runtime to the command-handler context's `ui`
 * (see the ctx.ui wiring in pi-rpc-server.ts). Upstream `ExtensionUIContext`
 * has the dialog methods but no slot methods, so this is the augmentation
 * slot-based extensions reach for.
 */
export interface PiDroidSlotUi {
  /** Mount/replace/remove a widget in a named slot (aboveEditor by default). */
  setWidget(
    key: string,
    factory: WidgetFactory | undefined,
    options?: { position?: "aboveEditor" | "belowEditor" | "sidebar" },
  ): void;
  setHeader(factory: WidgetFactory | undefined): void;
  setFooter(factory: WidgetFactory | undefined): void;
  /** Show a transient/overlay surface and resolve with its result. */
  custom<T>(
    factory: OverlayFactory<T>,
    options?: { overlay?: boolean; overlayOptions?: OverlayOptions },
  ): Promise<T>;
}

/**
 * A command handler's context under PiDroid: the upstream
 * `ExtensionCommandContext` with the four slot/overlay methods
 * (setWidget/setHeader/setFooter/custom) swapped from their terminal
 * `(tui, theme) => Component` factories to PiDroid's `Surface`-based A2UI
 * versions. The standard dialog/status methods (select, confirm, input,
 * editor, …) are inherited unchanged.
 */
export interface PiDroidCommandContext extends Omit<ExtensionCommandContext, "ui"> {
  ui: Omit<ExtensionUIContext, "setWidget" | "setHeader" | "setFooter" | "custom"> & PiDroidSlotUi;
}

export interface PiDroidExtensionAPI
  extends Omit<ExtensionAPI, "registerMessageRenderer" | "sendMessage" | "registerCommand"> {
  /**
   * Register a widget factory for a custom type. `W` narrows the returned
   * widget so callers with a specialized widget (e.g. FormWidget) keep their
   * precise type.
   */
  registerMessageRenderer<W extends Widget = Widget>(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => W,
  ): void;
  /**
   * Register a slash command. Same shape as upstream, but the handler's `ctx`
   * is PiDroid's slot-augmented command context.
   */
  registerCommand(
    name: string,
    options: Omit<RegisteredCommand, "name" | "sourceInfo" | "handler"> & {
      handler: (args: string, ctx: PiDroidCommandContext) => Promise<void>;
    },
  ): void;
  /** Send a custom message into the session (PiDroid's narrowed shape). */
  sendMessage(message: {
    customType: string;
    content: string;
    display: boolean;
    details?: unknown;
  }): void;
  ui: PiDroidExtensionUi;
}
