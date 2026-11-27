// The `device` built-in (plan 1d Task 9): `share` hands a file or a text to Android's share sheet, `notify` posts an
// agent notification that opens this conversation when tapped. Both go through `pidroid:device` (Rust `device_call`,
// core/pidroid-core/src/device.rs), which validates, authorizes and calls the platform.
//
// Each tool declares its `device:<op>` request with exactly the arguments the host call will carry, so the approval
// card shows them (F4) and an `Allow once` lease on the call covers that one host call (ruling O9). `share` asks by
// default; `notify.post` is allowed (spec §7.3). Both are `replay: "unsafe"` (pi-durable README "Tools"): they act
// outside the conversation, so a call cut off by a restart ends `interrupted` instead of sharing or posting twice.
//
// Why our own tools: pi-durable 1.6.1 ships no device tools (`dist/tools/index.d.ts`: read, write, edit, bash,
// powershell); they follow its `defineTool` shape.
import { AgentDoc, defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { JsonObject } from "@earendil-works/pi-ai";
import type { Context } from "@earendil-works/chord/context";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { notify, share } from "pidroid:device";
import { declareCapabilities } from "../../approvals.ts";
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
  return a === undefined ? [] : [{ kind: "device", op: "share", args: a }];
});
declareCapabilities("notify", (args, _cwd, conversationId) => [
  { kind: "device", op: "notify.post", args: notifyArgs(args, conversationId) },
]);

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

export const Device = defineExtension({ name: "device", tools: [shareTool, notifyTool] });
