// ask-before-sharing: a tool that hands a file to another app through Android's share sheet, with the user's approval.
//
// What only PiDroid has:
// - `pidroid:device`, the host module for device actions (share, notify, open) and device data (calendar), imported
//   like a package. Each op resolves with typed data (`share` with `{shown}`) and carries its result schema
//   (`share.toolSchema`), so the tool returns that data as it is;
// - a declared capability: `share_file` makes `call /device/share` on the file it names, so PiDroid asks the user on an
//   approval card showing that path *before* `execute()` runs, and the call parks (holding no process) until they
//   answer. If they deny it, the call ends `CapabilityDenied` and `execute()` never runs;
// - a tool view: how the app shows a `share_file` row.
//
// The extension's `package.json` (next to this file) declares both under its "pidroid" key: `capabilities` for the
// declared capability and `toolViews` for the tool view.
//
// The core checks the share again when it happens, against the grant the user's answer created, whatever the gate
// decided: a declaration only decides when the user is asked. Sharing a path the declaration did not name fails with
// `CapabilityRequired: call /device/share`.
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { share } from "pidroid:device";

const parameters = obj({
  path: str({ description: "Absolute path of the file to share, under /files, /workspace or /inbox." }),
  note: opt(str({ description: "Why the user might want to share it; shown to them." })),
});

const shareFile = defineTool({
  name: "share_file",
  description:
    "Open Android's share sheet for a file, so the user can send it to another app. Returns {shown}: " +
    '"activity" when the share sheet opened, "notification" when it waits as a notification the user taps.',
  parameters,
  // Programs and the model get `{shown}` as data, checked against the op's schema (its other branch is `{error}`).
  structuredOutputSchema: share.toolSchema,
  // Sharing is an effect outside the conversation: a call cut off by a restart is not run again.
  replay: "unsafe",
  execute: async (args, api, context) => {
    if (!args.path.startsWith("/")) {
      return { output: [{ type: "text", text: "path must be absolute" }], isError: true };
    }
    // Pass the call's context: the core then counts the approval the user gave this call.
    const { shown } = await share({ path: args.path }, context);
    // `details` is for the app (the tool view); `output` is what the model reads; `structuredOutput` is for programs.
    await api.details({ path: args.path, shown }, context);
    return { output: [{ type: "text", text: JSON.stringify({ shown }) }], structuredOutput: { shown } };
  },
});

export const AskBeforeSharing = defineExtension({
  name: "ask-before-sharing",
  tools: [shareFile],
  sections: [
    section(
      "sharing",
      () => "Use share_file only when the user asks to send a file somewhere. The user approves each share.",
    ),
  ],
});
