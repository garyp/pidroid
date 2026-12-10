// The `device` built-in (plan 1d Tasks 9, 15): `share` hands a file or a text to Android's share sheet, `notify` posts
// an agent notification that opens this conversation when tapped, `open_url` opens a link in another app. All go
// through `pidroid:device` (Rust `device_call`, core/pidroid-core/src/device.rs), which validates, authorizes and
// calls the platform.
//
// Each tool declares its `device:<op>` request with exactly the arguments the host call will carry, so the approval
// card shows them (F4) and an `Allow once` lease on the call covers that one host call (ruling O9). `share` asks by
// default, as does `intents.open` (every scheme, the card showing the exact URI; G2); `notify.post` is allowed (spec
// §7.3). All are `replay: "unsafe"` (pi-durable README "Tools"): they act
// outside the conversation, so a call cut off by a restart ends `interrupted` instead of sharing or posting twice.
//
// Why our own tools: pi-durable 1.6.1 ships no device tools (`dist/tools/index.d.ts`: read, write, edit, bash,
// powershell); they follow its `defineTool` shape.
import { AgentDoc, defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { JsonObject } from "@earendil-works/pi-ai";
import type { Context } from "@earendil-works/chord/context";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { notify, open, share } from "pidroid:device";
import { declareCapabilities, deviceRequest } from "../../approvals.ts";
import { resolveToolPath } from "../../tool-paths.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

type ShareArgs = { path: string } | { text: string; title?: string };

/**
 * The `share` host call's arguments for the tool's `args` in a conversation at `cwd`: `{path}` (resolved as the file
 * tools resolve it) or `{text, title?}`; `undefined` unless exactly one of `path` and `text` is given.
 */
export function shareArgs(args: JsonObject, cwd: string): ShareArgs | undefined {
  const { path, text, title } = args;
  if (typeof path === "string" && text === undefined && title === undefined) {
    return { path: resolveToolPath(path, cwd) };
  }
  if (typeof text === "string" && path === undefined) {
    return typeof title === "string" ? { text, title } : { text };
  }
  return undefined;
}

/** The `notify.post` host call's arguments: the tool's title and text, and its own conversation. */
export function notifyArgs(args: JsonObject, conversationId: string): { title: string; text: string; conversationId: string } {
  return { title: String(args.title), text: String(args.text), conversationId };
}

declareCapabilities("share", (args, cwd) => {
  const a = shareArgs(args, cwd);
  return a === undefined ? [] : [deviceRequest("call", "/device/share", "share", a)];
});
declareCapabilities("notify", (args, _cwd, conversationId) => [
  deviceRequest("call", "/device/notify", "post", notifyArgs(args, conversationId)),
]);

/** The `intents.open` host call's arguments: the tool's `url`, as given (the card shows it exactly). */
export function openArgs(args: JsonObject): { url: string } | undefined {
  return typeof args.url === "string" ? { url: args.url } : undefined;
}

declareCapabilities("open_url", args => {
  const a = openArgs(args);
  return a === undefined ? [] : [deviceRequest("call", "/device/open", "open", a)];
});

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

const shareTool = defineTool({
  name: "share",
  description:
    "Open Android's share sheet so the user can send a file or a text to another app. Give either path (a file " +
    "under /files, /workspace or /inbox, at most 64 MiB) or text (at most 100 KB, with an optional title). The user " +
    "approves each share. While PiDroid is in the background, the share sheet waits as a notification.",
  parameters: obj({
    path: opt(str({ description: "The file to share: an absolute path, or one relative to the working directory." })),
    text: opt(str({ description: "Text to share instead of a file." })),
    title: opt(str({ description: "A title for the shared text (at most 100 characters)." })),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const cwd = (await api.snapshot(AgentDoc, api.conversationId, context))?.cwd ?? DEFAULT_CWD;
    const a = shareArgs(args, cwd);
    if (a === undefined) return failure("Give either path or text (with an optional title), not both.");
    const { shown } = await share(a, context);
    await api.details({ ...("path" in a ? { path: a.path } : {}), shown }, context);
    const what = "path" in a ? a.path : "the text";
    const text =
      shown === "notification"
        ? `Posted a notification; the share sheet for ${what} opens when the user taps it.`
        : `Opened the share sheet for ${what}.`;
    return { output: [{ type: "text", text }] };
  },
});

const notifyTool = defineTool({
  name: "notify",
  description:
    "Post a notification to the user (marked as from the agent); tapping it opens this conversation. Title at most " +
    '100 characters, not starting with "PiDroid"; text at most 1,000 characters. At most 20 an hour.',
  parameters: obj({
    title: str({ description: "The notification's title." }),
    text: str({ description: "The notification's text." }),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    await notify(notifyArgs(args, String(api.conversationId)), context);
    return { output: [{ type: "text", text: "Notification posted." }] };
  },
});

const openUrlTool = defineTool({
  name: "open_url",
  description:
    "Open a link in another app on the phone: a web page (https://…), an email (mailto:…), a phone number (tel:…), " +
    "a map (geo:…) or any other app link. The user approves each link and sees it exactly. At most 8 KiB. While " +
    "PiDroid is in the background, the link waits as a notification.",
  parameters: obj({
    url: str({ description: "The absolute URI to open." }),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const a = openArgs(args);
    if (a === undefined) return failure("Give the url to open.");
    let shown: string;
    try {
      ({ shown } = await open(a, context));
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      return failure(message.replace(/^DeviceFailed: /, ""));
    }
    await api.details({ url: a.url, shown }, context);
    const text =
      shown === "notification"
        ? `Posted a notification; ${a.url} opens when the user taps it.`
        : `Opened ${a.url}.`;
    return { output: [{ type: "text", text }] };
  },
});

export const Device = defineExtension({ name: "device", tools: [shareTool, notifyTool, openUrlTool] });
