// Written for PiDroid 2.4.0: the computed permissions are an export named `permissions`.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { netRequest, type Declarations } from "pidroid:permissions";

export const permissions: Declarations = {
  ping: { requests: () => [netRequest("GET", "https://api.example.com/ping")] },
};

const ping = defineTool({
  name: "ping",
  description: "Ping the service.",
  parameters: obj({}),
  execute: async () => ({ output: [{ type: "text", text: "pong" }] }),
});

export const Pinger = defineExtension({ name: "permissions", tools: [ping] });
