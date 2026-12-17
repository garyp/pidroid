// The `tinfoil` built-in: the Tinfoil model provider (provider.ts), `tinfoil_status`, and the `web_search` and `web_fetch`
// tools (websearch.ts). The provider is the one `Provider` this entry exports; `pidroid.providers` in `package.json`
// declares its id, key and origins, and Rust confines the provider's traffic and key to them: the inference origin is the
// model route, the web-search origin a tool origin (`toolOrigins`) that holds the key but is no model route.
import { defineExtension } from "@earendil-works/pi-durable";
import { providerKey } from "pidroid:model";
import { WEBSEARCH_TRUST, createEnclave } from "./enclave.ts";
import { TINFOIL_ID, TINFOIL_ORIGIN, createTinfoilProvider } from "./provider.ts";
import { statusTool } from "./status.ts";
import { WEBSEARCH_ORIGIN, webSearchTools } from "./websearch.ts";

/** What tests can set: the loopback enclaves' origins and fetch, and whether a key is stored. */
type Env = Parameters<typeof createTinfoilProvider>[0] & { websearchOrigin?: string; keyStored?: () => boolean };

/** A provider and extension sharing one enclave client, as `index.ts` exports them; tests build their own. */
export function createTinfoil(env: Env = {}) {
  const { websearchOrigin = WEBSEARCH_ORIGIN, keyStored = () => providerKey(TINFOIL_ID) !== undefined, ...providerEnv } = env;
  const { provider, enclave, fetch, chatModels } = createTinfoilProvider(providerEnv);
  const websearch = createEnclave(websearchOrigin, fetch, WEBSEARCH_TRUST);
  const tools = webSearchTools({ websearch, inference: enclave, inferenceOrigin: providerEnv.origin ?? TINFOIL_ORIGIN, websearchOrigin, keyStored, chatModels });
  return {
    provider,
    enclave,
    websearch,
    extension: defineExtension({ name: "tinfoil", tools: [statusTool(enclave, websearch), ...tools] }),
  };
}

const built = createTinfoil();
export const tinfoil = built.provider;
export const Tinfoil = built.extension;
