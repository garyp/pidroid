// ask-before-sharing: a tool that hands a file to another app through Android's share sheet, with the user's approval.
//
// What only PiDroid has, in one file:
// - `pidroid:device`, the host module for device actions (share, notify), imported like a package;
// - a declared capability: `share_file` uses `device:share` on the file it names, so PiDroid asks the user on an
//   approval card showing that path *before* `execute()` runs, and the call parks (holding no process) until they
//   answer. If they deny it, the call ends `CapabilityDenied` and `execute()` never runs;
// - a tool view: how the app shows a `share_file` row.
//
// The extension's package.json declares both (the "pidroid" key). The `pidroid.capabilities` format is provisional
// until installing extensions arrives in Phase 2:
//
//   {
//     "name": "ask-before-sharing",
//     "version": "1.0.0",
//     "pidroid": {
//       "extensions": ["./ask-before-sharing.ts"],
//       "capabilities": {
//         "share_file": [{ "kind": "device", "op": "share", "args": { "path": "{args.path}" } }]
//       },
//       "toolViews": {
//         "share_file": { "displayName": "Share file", "icon": "share", "summary": "{args.path}" }
//       }
//     }
//   }
//
// The core checks the share again when it happens, against the grant the user's answer created, whatever the gate
// decided: a declaration only decides when the user is asked. Sharing a path the declaration did not name fails with
// `CapabilityRequired: device:share`.
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { share } from "pidroid:device";

const parameters = obj({
  path: str({ description: "Absolute path of the file to share, under /files, /workspace or /inbox." }),
  note: opt(str({ description: "Why the user might want to share it; shown to them." })),
});

const shareFile = defineTool({
  name: "share_file",
  description: "Open Android's share sheet for a file, so the user can send it to another app.",
  parameters,
  // Sharing is an effect outside the conversation: a call cut off by a restart is not run again.
  replay: "unsafe",
  execute: async (args, api, context) => {
    if (!args.path.startsWith("/")) {
      return { output: [{ type: "text", text: "path must be absolute" }], isError: true };
    }
    // Pass the call's context: the core then counts the approval the user gave this call.
    const { shown } = await share({ path: args.path }, context);
    // `details` is for the app (the tool view); `output` is what the model reads.
    await api.details({ path: args.path, shown }, context);
    const how = shown === "notification" ? "as a notification the user can tap" : "on screen";
    return { output: [{ type: "text", text: `Share sheet for ${args.path} shown ${how}.` }] };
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
