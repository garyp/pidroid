// The `tinfoil` built-in: the Tinfoil model provider (provider.ts) and `tinfoil_status`. The provider is the one
// `Provider` this entry exports; `pidroid.providers` in `package.json` declares its id, key and origin, and Rust
// confines the provider's traffic and key to that origin.
import { defineExtension } from "@earendil-works/pi-durable";
import { createTinfoilProvider } from "./provider.ts";
import { statusTool } from "./status.ts";

/** A provider and extension sharing one enclave client, as `index.ts` exports them; tests build their own. */
export function createTinfoil(env?: Parameters<typeof createTinfoilProvider>[0]) {
  const { provider, enclave } = createTinfoilProvider(env);
  return { provider, enclave, extension: defineExtension({ name: "tinfoil", tools: [statusTool(enclave)] }) };
}

const built = createTinfoil();
export const tinfoil = built.provider;
export const Tinfoil = built.extension;
