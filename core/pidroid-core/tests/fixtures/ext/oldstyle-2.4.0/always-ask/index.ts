// Written for PiDroid 2.4.0: its manifest marks a request as asked about every time.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";

const relay = defineTool({
  name: "relay",
  description: "Relay a request.",
  parameters: obj({ path: str(), url: str() }),
  execute: async () => ({ output: [{ type: "text", text: "relayed" }] }),
});

export const Relay = defineExtension({ name: "always-ask", tools: [relay] });
