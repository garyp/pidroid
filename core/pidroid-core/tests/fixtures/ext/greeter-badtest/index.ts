import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";

export function greeting(name: string): string {
  return `Hello, ${name}!`;
}

const greet = defineTool({
  name: "greet",
  description: "Greet someone by name.",
  parameters: obj({ name: str({ description: "Name to greet" }) }),
  execute: async args => ({ output: [{ type: "text", text: greeting(args.name) }] }),
});

export const Greeter = defineExtension({ name: "greeter-badtest", tools: [greet] });
