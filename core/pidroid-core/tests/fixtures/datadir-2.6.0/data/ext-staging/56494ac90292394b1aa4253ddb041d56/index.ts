import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";
import type { Context } from "@earendil-works/chord/context";

const greet = defineTool({
  name: "greet",
  description: "Greet someone by name and save the greeting to a file.",
  parameters: obj({
    name: str({ description: "Name to greet" }),
    path: str({ description: "Where to save the greeting, under /files or /workspace" }),
  }),
  execute: async (args, api, context: Context) => {
    const text = `Hello, ${args.name}!`;
    const written = await api.env.writeFile(args.path, text, context);
    if (!written.ok) return { output: [{ type: "text", text: `could not save: ${written.error.message}` }], isError: true };
    return { output: [{ type: "text", text }] };
  },
});

export const Greeter = defineExtension({ name: "greeter", tools: [greet] });
