// The `device` built-in (plan 1d Tasks 9, 15; Phase 6a Task 4; Phase 6b Task 5): `share` hands a file or a text to
// Android's share sheet, `notify` posts an agent notification that opens this conversation when tapped, `open_url`
// opens a link in another app. All go through the generated wrappers of `pidroid:device` (Rust `device_call` on the
// declared sources, core/pidroid-core/src/device/mod.rs), which validate, authorize and call the platform.
//
// Each tool's request is its op's builder's (`permissions`, `share.request`, …), carrying exactly the arguments the host
// call will carry, so the approval card shows them (F4) and an `Allow once` lease on the call covers that one host
// call (ruling O9). `/device/share` asks by default and only once at a time, as does `/device/open` (every scheme, the
// card showing the exact URI; G2); `/device/notify` is allowed (spec §7.3). All are `replay: "unsafe"` (pi-durable
// README "Tools"): they act outside the conversation, so a call cut off by a restart ends `interrupted` instead of
// sharing or posting twice.
//
// Each returns data (B47, P4): the op's value (`{shown}`) as `structuredOutput` and as its JSON for the model, checked
// against the op's `toolSchema`; a typed `DeviceError`, and the tool's own argument check, are `{error: {code, …}}`
// (`toolResult`, `errorResult`). The descriptions say what each value and error means.
//
// Why our own tools: pi-durable 1.8.0 ships no device tools (`dist/tools/index.d.ts`: read, write, edit, bash,
// powershell); they follow its `defineTool` shape.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { JsonObject } from "@earendil-works/pi-ai";
import type { Context } from "@earendil-works/chord/context";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { errorResult, notify, open, share, toolResult } from "pidroid:device";
import { definePiDroidExtension } from "pidroid:extension";
import { resolvePath } from "pidroid:files";
import type { Declarations } from "pidroid:permissions";

type ShareArgs = { path: string } | { text: string; title?: string };

/**
 * The `share` host call's arguments for the tool's `args` in a conversation at `cwd`: `{path}` (resolved as the file
 * tools resolve it) or `{text, title?}`; `undefined` unless exactly one of `path` and `text` is given.
 */
export function shareArgs(args: JsonObject, cwd: string): ShareArgs | undefined {
  const { path, text, title } = args;
  if (typeof path === "string" && text === undefined && title === undefined) {
    return { path: resolvePath(path, cwd) };
  }
  if (typeof text === "string" && path === undefined) {
    return typeof title === "string" ? { text, title } : { text };
  }
  return undefined;
}

/** The `/device/notify` `post` arguments: the tool's title and text, and its own conversation. */
export function notifyArgs(args: JsonObject, conversationId: string): { title: string; text: string; conversationId: string } {
  return { title: String(args.title), text: String(args.text), conversationId };
}

/** The `/device/open` `open` arguments: the tool's `url`, as given (the card shows it exactly). */
export function openArgs(args: JsonObject): { url: string } | undefined {
  return typeof args.url === "string" ? { url: args.url } : undefined;
}

export const permissions: Declarations = {
  share: {
    requests: (args, { cwd }) => {
      const a = shareArgs(args, cwd);
      return a === undefined ? [] : [share.request(a)];
    },
  },
  notify: { requests: (args, { conversationId }) => [notify.request(notifyArgs(args, conversationId))] },
  open_url: {
    requests: args => {
      const a = openArgs(args);
      return a === undefined ? [] : [open.request(a)];
    },
  },
};

/** The refusal of arguments the tool checks itself, as Rust refuses them (`invalid_args`). */
function invalidArgs(arg: string, rule: string) {
  return errorResult({ code: "invalid_args", arg, rule });
}

/**
 * What every device tool's description ends with: how errors come. The approval gate answers before the call runs, in
 * text; only refusals from the device call itself are data (approvals.ts `gate`).
 */
const ERRORS =
  "A refusal by the device comes as {error: {code, …}}. If the user says No on the approval card, the call does " +
  'not run and the result is the text "CapabilityDenied: Denied by the user: …".';

/** The `shown` sentence of share and open_url, for `what` (`the share sheet`, `the link`). */
const shownSentence = (what: string) =>
  `Returns {shown}: "activity" when ${what} opened, "notification" when it waits as a notification the user taps.`;

const shareTool = defineTool({
  name: "share",
  description:
    "Open Android's share sheet so the user can send a file or a text to another app. Give either path (a file " +
    "under /files, /workspace or /inbox, at most 64 MiB) or text (at most 100 KB, with an optional title). The user " +
    "approves each share. While PiDroid is in the background, the share sheet waits as a notification. " +
    `${shownSentence("the share sheet")} ${ERRORS}`,
  structuredOutputSchema: share.toolSchema,
  parameters: obj({
    path: opt(str({ description: "The file to share: an absolute path, or one relative to the working directory." })),
    text: opt(str({ description: "Text to share instead of a file." })),
    title: opt(str({ description: "A title for the shared text (at most 100 characters)." })),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    if (api.env === undefined) return errorResult({ code: "device_error", detail: "No execution environment is configured" });
    const a = shareArgs(args, api.env.cwd);
    if (a === undefined) return invalidArgs("path", "oneOf");
    return toolResult(() => share(a, context), {
      details: ({ shown }) => ({ ...("path" in a ? { path: a.path } : {}), shown }),
    });
  },
});

const notifyTool = defineTool({
  name: "notify",
  description:
    "Post a notification to the user (marked as from the agent); tapping it opens this conversation. Title at most " +
    '100 characters, not starting with "PiDroid"; text at most 1,000 characters. At most 20 an hour. Returns ' +
    '{shown: "notification"}. Error rate_limited (with retryAfterMs) means the hourly limit is reached. ' +
    ERRORS,
  structuredOutputSchema: notify.toolSchema,
  parameters: obj({
    title: str({ description: "The notification's title." }),
    text: str({ description: "The notification's text." }),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) =>
    toolResult(() => notify(notifyArgs(args, String(api.conversationId)), context)),
});

const openUrlTool = defineTool({
  name: "open_url",
  description:
    "Open a link in another app on the phone: a web page (https://…), an email (mailto:…), a phone number (tel:…), " +
    "a map (geo:…) or any other app link. The user approves each link and sees it exactly. At most 8 KiB. While " +
    "PiDroid is in the background, the link waits as a notification. " +
    `${shownSentence("the link")} Error device_error with detail names a link no app can open. ${ERRORS}`,
  structuredOutputSchema: open.toolSchema,
  parameters: obj({
    url: str({ description: "The absolute URI to open." }),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const a = openArgs(args);
    if (a === undefined) return invalidArgs("url", "required");
    return toolResult(() => open(a, context), { details: ({ shown }) => ({ url: a.url, shown }) });
  },
});

export const Device = defineExtension({ name: "device", tools: [shareTool, notifyTool, openUrlTool] });

export default definePiDroidExtension({ ...Device, permissions });
