// `pidroid:surface` (spec §7.4): refreshes the data of surfaces pinned to Home, over the Rust `surface_update` host
// function. A surface is addressed by the A2UI `surfaceId` it was pinned from; with `conversationId`, only the pins
// made from that conversation change (F12). Rust authorizes `write /ui/surfaces` (default allow), applies the update with
// A2UI `updateDataModel` semantics (`path` a JSON Pointer; `"/"` replaces the whole data model, which must be an
// object; missing parents are created as objects) and caps the result (`value` ≤ 64 KiB; the surface within its pin
// cap), all or nothing. Pinning stays the user's: `update()` cannot create, change the components of, or remove a
// surface. Each built-in imports its own instance (build-plugin.mjs).
//
// `apply()` (Task 4) is the a2ui built-in's own: `render_ui` updates a surface in place, and its pinned copies with it,
// over the `surface_apply` host function. Rust refuses it to an instance bound to any other extension (P7: an
// extension's API stays `update()`, spec §7.4), but that check is advisory: the extension name comes from JS, so it is
// not a boundary. Rust's `write /ui/surfaces` authorization and its per-pin checks are.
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
  /**
   * Applies A2UI v1.0 `messages` (a `render_ui` call's) to the surfaces pinned from `opts.conversationId` under each
   * message's `surfaceId`, as Rust's `SurfaceStore::apply_messages` says; resolves with how many pins changed. Meant
   * for the a2ui built-in: for any other extension Rust refuses (`CapabilityDenied`), an advisory check, since the
   * name comes from JS. A refusal (`CapabilityDenied`, `invalid`, `LimitExceeded`) rejects and changes nothing.
   */
  apply(messages: unknown[], opts: { conversationId: string }, context?: Context): Promise<{ updated: number }>;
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
    apply: async (messages, opts, context) => {
      const call = context === undefined ? undefined : callOf(context);
      return hostCallUntil<{ updated: number }>(
        "surface_apply",
        { ext, ...(call === undefined ? {} : { call }), conversationId: opts.conversationId, messages },
        context?.abortSignal,
      );
    },
  };
}
