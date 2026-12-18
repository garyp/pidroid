// `pidroid:ui`: draws A2UI surfaces in the app's UI slots, over the Rust `ui_slot_set` and `ui_slot_update` host
// functions. A slot surface belongs to the extension that set it, under a key the extension picks; setting the same
// (slot, key) again replaces it, and `undefined` removes it. Rust authorizes `write /ui/surfaces` (default allow),
// checks the surface against the slot's catalog and size caps, and applies it all or nothing. Surfaces vanish with the
// extension (disable, uninstall) and are dropped at boot when their extension did not load.
import type { Context } from "@earendil-works/chord/context";
import { callOf } from "../approvals.ts";
import { hostCallUntil } from "../host.ts";

/** An A2UI surface for a slot. `catalogId` defaults to `pidroid-app`, the app's superset catalog. */
export interface SlotSurface {
  components: unknown[];
  data?: unknown;
  catalogId?: string;
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Sets (or, with `surface` undefined, removes) the surface under `key` in `slot` (`status`, `statusLine`,
   * `aboveComposer` or `belowComposer`). With `opts.conversationId` the surface shows in that conversation only;
   * `opts.order` sorts it among the slot's surfaces. Inside a tool call, pass its `context` so Rust names the call.
   * A refusal (`CapabilityDenied`, `invalid`, `LimitExceeded`) rejects and changes nothing.
   */
  setSlot(
    slot: string,
    key: string,
    surface: SlotSurface | undefined,
    opts?: { conversationId?: string; order?: number },
    context?: Context,
  ): Promise<void>;
  /**
   * Sets `value` at JSON Pointer `path` in the data model of this extension's surface under `key` in `slot`, with A2UI
   * `updateDataModel` semantics. A refusal rejects and changes nothing.
   */
  updateSlot(
    slot: string,
    key: string,
    path: string,
    value: unknown,
    opts?: { conversationId?: string },
    context?: Context,
  ): Promise<void>;
} {
  return {
    ext,
    setSlot: async (slot, key, surface, opts, context) => {
      const call = context === undefined ? undefined : callOf(context);
      await hostCallUntil<unknown>(
        "ui_slot_set",
        {
          ext,
          ...(call === undefined ? {} : { call }),
          slot,
          key,
          ...(opts?.conversationId === undefined ? {} : { conversationId: opts.conversationId }),
          ...(surface === undefined ? {} : { surface }),
          ...(opts?.order === undefined ? {} : { order: opts.order }),
        },
        context?.abortSignal,
      );
    },
    updateSlot: async (slot, key, path, value, opts, context) => {
      if (value === undefined) throw new Error("invalid: value is undefined");
      const call = context === undefined ? undefined : callOf(context);
      await hostCallUntil<unknown>(
        "ui_slot_update",
        {
          ext,
          ...(call === undefined ? {} : { call }),
          slot,
          key,
          ...(opts?.conversationId === undefined ? {} : { conversationId: opts.conversationId }),
          path,
          value,
        },
        context?.abortSignal,
      );
    },
  };
}
