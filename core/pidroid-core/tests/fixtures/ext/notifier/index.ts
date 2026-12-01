// Calls its own `pidroid:device` instance, which Rust bound to the name "notifier": a notification (allowed by
// default) and a link (asked by default, so without the user's answer it is refused and audited under that name).
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";
import { notify, open } from "pidroid:device";
import { describe } from "./lib/text";

const notifyUser = defineTool({
  name: "notify_user",
  description: "Post a notification to the user.",
  parameters: obj({ text: str({ description: "What to tell the user" }) }),
  execute: async (args, _api, context) => {
    const { shown } = await notify({ title: "Reminder", text: args.text }, context);
    let opened = "opened";
    try {
      await open({ url: "https://example.com/" }, context);
    } catch (e) {
      opened = (e as Error).message.split(":")[0];
    }
    return { output: [{ type: "text", text: `${describe(shown)}, open: ${opened}` }] };
  },
});

export const Notifier = defineExtension({ name: "notifier", tools: [notifyUser] });
