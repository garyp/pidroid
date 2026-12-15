// The `near-ai` built-in: the NEAR AI model provider (provider.ts) and `near_status`. The provider is the one `Provider`
// this entry exports; `pidroid.providers` in `package.json` declares its id, key and origins, and Rust confines the
// provider's traffic and key to those origins.
import { defineExtension } from "@earendil-works/pi-durable";
import { createNearAiProvider } from "./provider.ts";
import { statusTool } from "./status.ts";

/** A provider and extension sharing one gateway client, as `index.ts` exports them; tests build their own. */
export function createNearAi(env?: Parameters<typeof createNearAiProvider>[0]) {
  const { provider, gateway } = createNearAiProvider(env);
  return { provider, gateway, extension: defineExtension({ name: "near-ai", tools: [statusTool(gateway)] }) };
}

const built = createNearAi();
export const nearAi = built.provider;
export const NearAi = built.extension;
