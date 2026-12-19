// `pidroid:device` (spec §7.2, §7.3; plan 1d Tasks 9, 15; Phase 6a Task 4; Phase 6b Task 4): the typed wrappers of
// the declared device sources (`core/schema/device-sources.json`), generated into `../generated/device-sources.ts`
// (`npm run gen:types`) and bound here to the extension's name. Each op sends `{ext, call?, abortId?, path, args}` to
// `device_read` (a `read` op) or `device_call` (a `call` op): `path` the source root, `args` the op's arguments with
// `op` naming the op (B18), keys sorted as Rust stores the request (`deviceRequest`, P3).
// `share` hands a VFS file (under /files, /workspace or /inbox, at most 64 MiB) or a text (at most 100 KB) to
// Android's share sheet; `notify` posts an agent notification ("From the agent"; tapping it opens `conversationId`);
// `open` opens a link of any scheme in another app (Android's ACTION_VIEW; `call /device/open` asks by default);
// `calendar.list`, `.events`, `.search` and `.event` read the calendars the user picked, as JSCalendar data.
// Rust validates the arguments, authorizes the request and checks the reply against the op's result schema. While the
// app is in the background, Android lets no app start an activity, so a share becomes a notification the user taps:
// `shown` says which. A refusal or failure rejects with a typed `DeviceError` (B46, P29), never a sentence: e.g. a
// 21st notification in an hour is `rate_limited`, and a link no app opens is `device_error` with `detail`
// `No app on this device can open <scheme>: links.`. Inside a tool call, pass its `context` so the user's
// `Allow once` on that call covers the op (ruling O9). Each built-in imports its own instance (build-plugin.mjs).
//
// A task that posts a notification with `tap: {taskId, key}` (key: a nonce it generates, 16-64 characters of
// [A-Za-z0-9_-]) can sleep on `NotificationTapped.key(key)`: the user's tap opens the conversation and delivers that
// signal (`{at}`, name `pidroid.notification-tapped`).
import { callOf, deviceRequest, NotificationTapped } from "../approvals.ts";
import { bindSources, type DeviceInvoke } from "../generated/device-sources.ts";
import { hostCallUntil } from "../host.ts";

export type * from "../generated/device-sources.ts";

/**
 * The fields of a typed device error (Rust `device::result::DeviceError`, B46): `code` and its fields. Its JSON Schema
 * is `core/schema/device/error.json` (`DEVICE_ERROR_SCHEMA`, the error branch of each op's `toolSchema`).
 */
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

/** The wrappers of every declared source, bound to extension `ext` (P3: `share`, `notify`, `open`, `calendar`). */
export function bind(ext: string): { readonly ext: string; readonly NotificationTapped: typeof NotificationTapped } & ReturnType<typeof bindSources> {
  const invoke: DeviceInvoke = async (verb, path, op, args, context) => {
    const id = context === undefined ? undefined : callOf(context);
    const request = deviceRequest(verb, path, op, args);
    try {
      // A request that asks on the call's card waits for the answer; aborting the call stops waiting.
      return await hostCallUntil<unknown>(
        verb === "read" ? "device_read" : "device_call",
        { ext, ...(id === undefined ? {} : { call: id }), path: request.path, args: request.args },
        context?.abortSignal,
      );
    } catch (e) {
      throw typed(e);
    }
  };
  return { ext, NotificationTapped, ...bindSources(invoke) };
}
