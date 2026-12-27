// Builds the Tinfoil built-in: the model provider (provider.ts), `tinfoil_status`, and the deferred `web_search` and
// `tinfoil_web_fetch` tools (websearch.ts). The extension's prompt section names the web tools only while a Tinfoil key
// is stored, so the model looks for them (`tool_search`) only then; a call without a key fails with a message saying
// so. Tests build their own against loopback enclaves.
import { defineExtension, section } from "@earendil-works/pi-durable";
import { providerKey } from "pidroid:model";
import { WEBSEARCH_TRUST, createEnclave } from "./enclave.ts";
import { TINFOIL_ID, TINFOIL_ORIGIN, createTinfoilProvider } from "./provider.ts";
import { statusTool } from "./status.ts";
import { WEBSEARCH_ORIGIN, webSearchTools } from "./websearch.ts";

/** The section's text while a key is stored (rendered as `<tinfoil_web>…</tinfoil_web>`). */
const WEB_HINT =
  "Web search is available: the deferred tools `web_search` (search the web) and `tinfoil_web_fetch` (read pages) " +
  "load with `tool_search`. The user is asked before a use, unless they have allowed it.";

/** What tests can set: the loopback enclaves' origins and fetch, and whether a key is stored. */
type Env = Parameters<typeof createTinfoilProvider>[0] & { websearchOrigin?: string; keyStored?: () => boolean };

/** The provider and the extension (status and web tools), sharing one enclave client. */
export function createTinfoil(env: Env = {}) {
  const { websearchOrigin = WEBSEARCH_ORIGIN, keyStored = () => providerKey(TINFOIL_ID) !== undefined, ...providerEnv } = env;
  const { provider, enclave, fetch, chatModels, searchPrice, cacheSecret } = createTinfoilProvider(providerEnv);
  const websearch = createEnclave(websearchOrigin, fetch, WEBSEARCH_TRUST);
  const { tools: webTools, permissions } = webSearchTools({ websearch, inference: enclave, inferenceOrigin: providerEnv.origin ?? TINFOIL_ORIGIN, websearchOrigin, keyStored, chatModels, searchPrice, cacheSecret });
  return {
    provider,
    enclave,
    websearch,
    webTools,
    permissions,
    extension: defineExtension({
      name: "tinfoil",
      tools: [statusTool(enclave, websearch), ...webTools],
      sections: [section("tinfoil_web", () => (keyStored() ? WEB_HINT : undefined))],
    }),
  };
}
