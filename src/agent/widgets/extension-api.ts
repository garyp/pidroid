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
 * `registerCommand`, `appendEntry`, `on`, etc. are inherited unchanged.
 *
 * Usage: `const piX = pi as unknown as PiDroidExtensionAPI;`
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Widget, CustomMessageLite } from "./widget";
import type { Surface } from "./surface";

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

export interface PiDroidExtensionAPI
  extends Omit<ExtensionAPI, "registerMessageRenderer" | "sendMessage"> {
  /**
   * Register a widget factory for a custom type. `W` narrows the returned
   * widget so callers with a specialized widget (e.g. FormWidget) keep their
   * precise type.
   */
  registerMessageRenderer<W extends Widget = Widget>(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => W,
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
