// `pidroid:device` (spec §7.2, §7.3; plan 1d Tasks 9, 15): device actions over the Rust `device_call` host function.
// `share` hands a VFS file (under /files, /workspace or /inbox, at most 64 MiB) or a text (at most 100 KB) to
// Android's share sheet; `notify` posts an agent notification ("From the agent"; tapping it opens `conversationId`);
// `open` opens a link of any scheme in another app (Android's ACTION_VIEW; `call /device/open` asks by default).
// Rust validates the arguments, authorizes `call /device/<source>` with exactly these arguments (`/device/share` asks by default;
// `/device/notify` is allowed, at most 20 per hour) and, for a file, `read /fs/<mount>/…` on its path. While the app
// is in the background, Android lets no app start an activity, so a share becomes a notification the user taps:
// `shown` says which. Each built-in imports its own instance (build-plugin.mjs).
import type { Context } from "@earendil-works/chord/context";
import { callOf } from "../approvals.ts";
import { hostCallUntil } from "../host.ts";

/** How a device action reached the user. */
export type Shown = { shown: string };

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Opens the share sheet for the file at absolute VFS `path`, or for `text` (with an optional `title`). Inside a tool
   * call, pass its `context` so the user's `Allow once` on that call covers the share (ruling O9). A refusal
   * (`CapabilityRequired`, `CapabilityDenied`, `invalid`) rejects.
   */
  share(args: { path: string } | { text: string; title?: string }, context?: Context): Promise<Shown>;
  /**
   * Posts an agent notification. `title` ≤ 100 characters and not starting "PiDroid"; `text` ≤ 1,000 characters;
   * tapping it opens conversation `conversationId` (a decimal Durable conversation id, as Rust's `valid_conversation_id`
   * checks), or the Inbox without one. More than 20 an hour rejects `LimitExceeded`.
   */
  notify(args: { title: string; text: string; conversationId?: string }, context?: Context): Promise<Shown>;
  /**
   * Opens `url` (an absolute URI of any scheme, at most 8 KiB) in another app. The card shows the exact URI; pass the
   * tool call's `context` so `Allow once` covers it. "No app opens it" rejects `DeviceFailed: No app on this device
   * can open <scheme>: links.`
   */
  open(args: { url: string }, context?: Context): Promise<Shown>;
} {
  const call = async (op: string, args: object, context: Context | undefined): Promise<Shown> => {
    const id = context === undefined ? undefined : callOf(context);
    // A request that asks on the call's card waits for the answer; aborting the call stops waiting.
    return hostCallUntil<Shown>("device_call", { ext, ...(id === undefined ? {} : { call: id }), op, args }, context?.abortSignal);
  };
  return {
    ext,
    share: (args, context) => call("share", args, context),
    notify: (args, context) => call("notify.post", args, context),
    open: (args, context) => call("intents.open", args, context),
  };
}
