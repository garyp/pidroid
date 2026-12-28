// Written for PiDroid 2.4.0: it imports `redactTitle`.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";
import { redactTitle } from "pidroid:secrets";

const tidy = defineTool({
  name: "tidy",
  description: "Tidy a title.",
  parameters: obj({ title: str() }),
  execute: async ({ title }) => ({ output: [{ type: "text", text: await redactTitle(title) }] }),
});

export const Tidy = defineExtension({ name: "redact-title", tools: [tidy] });
