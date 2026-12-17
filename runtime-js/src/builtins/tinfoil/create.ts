// Builds the Tinfoil built-in's parts: the model provider (provider.ts), `tinfoil_status`, and (as the `tinfoil-web`
// extension, installed only while a Tinfoil key is stored: keyed-tools.ts) the `web_search` and `tinfoil_web_fetch` tools
// (websearch.ts). `index.ts` and `instance.ts` use it; tests build their own against loopback enclaves.
import { defineExtension } from "@earendil-works/pi-durable";
import { providerKey } from "pidroid:model";
import { WEBSEARCH_TRUST, createEnclave } from "./enclave.ts";
import { TINFOIL_ID, TINFOIL_ORIGIN, createTinfoilProvider } from "./provider.ts";
import { statusTool } from "./status.ts";
import { WEBSEARCH_ORIGIN, webSearchTools } from "./websearch.ts";

/** What tests can set: the loopback enclaves' origins and fetch, and whether a key is stored. */
type Env = Parameters<typeof createTinfoilProvider>[0] & { websearchOrigin?: string; keyStored?: () => boolean };

/** A provider and extensions sharing one enclave client. */
export function createTinfoil(env: Env = {}) {
  const { websearchOrigin = WEBSEARCH_ORIGIN, keyStored = () => providerKey(TINFOIL_ID) !== undefined, ...providerEnv } = env;
  const { provider, enclave, fetch, chatModels } = createTinfoilProvider(providerEnv);
  const websearch = createEnclave(websearchOrigin, fetch, WEBSEARCH_TRUST);
  const tools = webSearchTools({ websearch, inference: enclave, inferenceOrigin: providerEnv.origin ?? TINFOIL_ORIGIN, websearchOrigin, keyStored, chatModels });
  return {
    provider,
    enclave,
    websearch,
    extension: defineExtension({ name: "tinfoil", tools: [statusTool(enclave, websearch)] }),
    webExtension: defineExtension({ name: "tinfoil-web", tools }),
  };
}
