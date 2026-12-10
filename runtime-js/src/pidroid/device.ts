// `pidroid:device` (spec §7.2, §7.3; plan 1d Tasks 9, 15; Phase 6a Task 4): device actions over the Rust
// `device_call` host function, on the declared sources (`core/schema/device-sources.json`). Each wrapper sends
// `{ext, call?, abortId?, path, args}`: `path` the source root, `args` the op's arguments with `op` naming the op
// (B18), keys sorted as Rust stores the request (`deviceRequest`, P3).
// `share` hands a VFS file (under /files, /workspace or /inbox, at most 64 MiB) or a text (at most 100 KB) to
// Android's share sheet; `notify` posts an agent notification ("From the agent"; tapping it opens `conversationId`);
// `open` opens a link of any scheme in another app (Android's ACTION_VIEW; `call /device/open` asks by default).
// Rust validates the arguments, authorizes the request (`call /device/share` asks by default and only once at a time;
// `call /device/notify` is allowed, at most 20 per hour) and, for a file, `read /fs/<mount>/…` on its path. While the
// app is in the background, Android lets no app start an activity, so a share becomes a notification the user taps:
// `shown` says which. A refusal or failure rejects with a typed `DeviceError` (B46, P29), never a sentence. Each
// built-in imports its own instance (build-plugin.mjs).
import type { Context } from "@earendil-works/chord/context";
import type { JsonObject } from "@earendil-works/pi-ai";
import { callOf, deviceRequest } from "../approvals.ts";
import { hostCallUntil } from "../host.ts";

/** How a device action reached the user (`core/schema/device/shown.json`). */
export type Shown = { shown: "activity" | "notification" };

/** The fields of a typed device error (Rust `device::result::DeviceError`, B46): `code` and its fields. */
export type DeviceErrorData =
  | { code: "capability_required"; verb: string; path: string }
  | { code: "capability_denied"; verb: string; path: string }
  | { code: "none_allowed"; items: string[] }
  | { code: "permission_off"; source: string; permission: string }
  | { code: "rate_limited"; source: string; retryAfterMs: number }
  | { code: "invalid_args"; arg: string; rule: string }
  | { code: "unsupported"; source: string }
  | { code: "device_error"; detail: string };

/** The host-call error text a typed device error crosses the boundary as (P29): this prefix, then its JSON. */
const PREFIX = "DeviceError ";

/**
 * A device call's typed refusal or failure (B46, P29). `message` is the code alone (`String(e)` reads
 * `DeviceError: rate_limited`); `data` holds the code and its fields as Rust sent them. No sentence: a tool turns it
 * into its own text.
 */
export class DeviceError extends Error {
  readonly code: string;
  readonly data: DeviceErrorData;

  constructor(data: DeviceErrorData) {
    super(data.code);
    this.name = "DeviceError";
    this.code = data.code;
    this.data = data;
  }
}

/** `e` as a `DeviceError` when it is Rust's typed device error text, else `e` unchanged. */
function typed(e: unknown): unknown {
  if (!(e instanceof Error) || !e.message.startsWith(PREFIX)) return e;
  let data: unknown;
  try {
    data = JSON.parse(e.message.slice(PREFIX.length));
  } catch {
    return e;
  }
  const code = (data as { code?: unknown } | null)?.code;
  return typeof code === "string" ? new DeviceError(data as DeviceErrorData) : e;
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Opens the share sheet for the file at absolute VFS `path`, or for `text` (with an optional `title`). Inside a tool
   * call, pass its `context` so the user's `Allow once` on that call covers the share (ruling O9). A refusal rejects
   * with a `DeviceError` (`capability_required`, `capability_denied`, `invalid_args`, …).
   */
  share(args: { path: string } | { text: string; title?: string }, context?: Context): Promise<Shown>;
  /**
   * Posts an agent notification. `title` ≤ 100 characters and not starting "PiDroid"; `text` ≤ 1,000 characters;
   * tapping it opens conversation `conversationId` (a decimal Durable conversation id, as Rust's
   * `valid_conversation_id` checks), or the Inbox without one. More than 20 an hour rejects with a `rate_limited`
   * `DeviceError`.
   */
  notify(args: { title: string; text: string; conversationId?: string }, context?: Context): Promise<Shown>;
  /**
   * Opens `url` (an absolute URI of any scheme, at most 8 KiB) in another app. The card shows the exact URI; pass the
   * tool call's `context` so `Allow once` covers it. "No app opens it" rejects with a `device_error` `DeviceError`
   * whose `detail` is `No app on this device can open <scheme>: links.`
   */
  open(args: { url: string }, context?: Context): Promise<Shown>;
} {
  const call = async (source: string, op: string, args: JsonObject, context: Context | undefined): Promise<Shown> => {
    const id = context === undefined ? undefined : callOf(context);
    const request = deviceRequest("call", source, op, args);
    try {
      // A request that asks on the call's card waits for the answer; aborting the call stops waiting.
      return await hostCallUntil<Shown>(
        "device_call",
        { ext, ...(id === undefined ? {} : { call: id }), path: request.path, args: request.args },
        context?.abortSignal,
      );
    } catch (e) {
      throw typed(e);
    }
  };
  return {
    ext,
    share: (args, context) => call("/device/share", "share", args, context),
    notify: (args, context) => call("/device/notify", "post", args, context),
    open: (args, context) => call("/device/open", "open", args, context),
  };
}
