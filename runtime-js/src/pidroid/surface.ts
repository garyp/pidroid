// `pidroid:surface` (spec §7.4): refreshes the data of surfaces pinned to Home, over the Rust `surface_update` host
// function. A surface is addressed by the A2UI `surfaceId` it was pinned from; with `conversationId`, only the pins
// made from that conversation change (F12). Rust authorizes `surface:write` (default allow), applies the update with
// A2UI `updateDataModel` semantics (`path` a JSON Pointer; `"/"` replaces the whole data model, which must be an
// object; missing parents are created as objects) and caps the result (`value` ≤ 64 KiB; the surface within its pin
// cap), all or nothing. Pinning stays the user's: this module cannot create, change the components of, or remove a
// surface. Each built-in imports its own instance (build-plugin.mjs).
import type { Context } from "@earendil-works/chord/context";
import { callOf } from "../approvals.ts";
import { hostCallUntil } from "../host.ts";

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Sets `value` at `path` in the data of every pinned surface with A2UI id `surfaceId` (only those pinned from
   * `opts.conversationId`, when given); resolves with how many changed (0 when none matches). Inside a tool call,
   * pass its `context` so Rust names the call (ruling O9). A refusal (`CapabilityDenied`, `invalid`,
   * `LimitExceeded`) rejects and changes nothing.
   */
  update(
    surfaceId: string,
    path: string,
    value: unknown,
    opts?: { conversationId?: string },
    context?: Context,
  ): Promise<{ updated: number }>;
} {
  return {
    ext,
    update: async (surfaceId, path, value, opts, context) => {
      if (value === undefined) throw new Error("invalid: value is undefined");
      const call = context === undefined ? undefined : callOf(context);
      const conversationId = opts?.conversationId;
      // A request that asks on the call's card waits for the answer; aborting the call stops waiting.
      return hostCallUntil<{ updated: number }>(
        "surface_update",
        {
          ext,
          ...(call === undefined ? {} : { call }),
          ...(conversationId === undefined ? {} : { conversationId }),
          surfaceId,
          path,
          value,
        },
        context?.abortSignal,
      );
    },
  };
}
