// Tinfoil's model provider: OpenAI chat completions to Tinfoil's inference origin, through the enclave client
// (enclave.ts), which verifies the enclave and seals every request body.
//
// Built as upstream's README (pi-ai 1.8.0, "Custom Providers", `createProvider`) recommends: `createProvider` with
// `openAICompletionsApi()` and `envApiKeyAuth`, which resolves the stored credential (here the key's placeholder:
// egress swaps in the real key for `https://inference.tinfoil.sh` only). pi-ai passes `options.fetch` to the OpenAI
// client (`dist/api/openai-completions.js`, `createClient`), so every chat request, and the SDK's retries, go through
// the enclave client's fetch; the provider sets it on every call and ignores any other.
import { createAssistantMessageEventStream, envApiKeyAuth } from "@earendil-works/pi-ai";
import type { AssistantMessageEventStream, Model, ProviderStreams } from "@earendil-works/pi-ai";
import { createProvider } from "@earendil-works/pi-ai/models";
import type { Provider } from "@earendil-works/pi-ai/models";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { providerFetch } from "pidroid:model";
import { FAILURE_PREFIX, createEnclave } from "./enclave.ts";
import type { Enclave, EnclaveEnv } from "./enclave.ts";

/** The provider's id, as `package.json` `pidroid.providers` declares it. */
export const TINFOIL_ID = "ext-tinfoil";
/** Tinfoil's inference origin: the only origin the provider reaches. */
export const TINFOIL_ORIGIN = "https://inference.tinfoil.sh";

/** One chat model of `/v1/models`: id, display name, context window (tokens), image input, and USD per million tokens. */
type TinfoilModel = { id: string; name: string; contextWindow: number; image: boolean; input: number; output: number; cacheRead?: number };

/**
 * The chat models Tinfoil's keyless `GET /v1/models` listed (each one `type: "chat"` with tool calling). PiDroid does
 * not refresh a provider's model list, so a model Tinfoil adds later appears with the next version of this extension.
 */
const MODELS: readonly TinfoilModel[] = [
  { id: "deepseek-v4-1-flash", name: "DeepSeek V4.1 Flash", contextWindow: 1048576, image: true, input: 0.6, output: 1.45, cacheRead: 0.01 },
  { id: "glm-5-3", name: "GLM-5.3", contextWindow: 1048576, image: false, input: 1.8, output: 5.75, cacheRead: 0.45 },
  { id: "inkling-2-small", name: "Inkling 2 Small", contextWindow: 524288, image: true, input: 0.3, output: 1, cacheRead: 0.03 },
  { id: "kimi-k3-1-pro", name: "Kimi K3.1 Pro", contextWindow: 1048576, image: true, input: 4, output: 20, cacheRead: 0.4 },
  { id: "llama3-3-70b", name: "Llama 3.3 70B", contextWindow: 131072, image: false, input: 1.75, output: 2.75 },
  { id: "gemma4-31b", name: "Gemma 4 31B", contextWindow: 262144, image: true, input: 0.4, output: 1 },
  { id: "gpt-oss-120b", name: "GPT-OSS 120B", contextWindow: 131072, image: false, input: 0.15, output: 0.6 },
];

/** The output cap of a request: models differ and the router takes no cap from `/v1/models`, so this one is for all. */
const MAX_TOKENS = 16384;

/**
 * `m` as a pi-ai model. `reasoning` is false: Tinfoil's models take their thinking switches as `chat_template_kwargs`,
 * which pi-ai's OpenAI-completions API does not send, so no thinking level is offered.
 */
function modelOf(origin: string, m: TinfoilModel): Model<"openai-completions"> {
  return {
    id: m.id,
    name: m.name,
    api: "openai-completions",
    provider: TINFOIL_ID,
    baseUrl: `${origin}/v1`,
    reasoning: false,
    input: m.image ? ["text", "image"] : ["text"],
    cost: { input: m.input, output: m.output, cacheRead: m.cacheRead ?? 0, cacheWrite: 0 },
    contextWindow: m.contextWindow,
    maxTokens: Math.min(MAX_TOKENS, m.contextWindow),
  };
}

/**
 * `source`'s events, with a failed request's message cut to start at {@link FAILURE_PREFIX}: the OpenAI SDK prefixes a
 * failed fetch with "Connection error.", which says nothing the user needs.
 */
function trimmed(source: AssistantMessageEventStream): AssistantMessageEventStream {
  const out = createAssistantMessageEventStream();
  void (async () => {
    try {
      for await (const event of source) {
        if (event.type === "error") {
          const at = event.error.errorMessage?.indexOf(FAILURE_PREFIX) ?? -1;
          if (at > 0) event.error.errorMessage = event.error.errorMessage!.slice(at);
        }
        out.push(event);
      }
    } finally {
      out.end();
    }
  })();
  return out;
}

/** `streams` with `fetch` set on every call. */
function through(streams: ProviderStreams, fetchImpl: typeof fetch): ProviderStreams {
  return {
    stream: (model, context, options) => trimmed(streams.stream(model, context, { ...options, fetch: fetchImpl })),
    streamSimple: (model, context, options) => trimmed(streams.streamSimple(model, context, { ...options, fetch: fetchImpl })),
  };
}

/**
 * The Tinfoil provider and its enclave client. `env` replaces parts of the client's surroundings: tests point `origin`
 * at a loopback enclave and fix the clock, the challenge and the verifier.
 */
export function createTinfoilProvider(env: Partial<EnclaveEnv> = {}): { provider: Provider; enclave: Enclave } {
  const origin = env.origin ?? TINFOIL_ORIGIN;
  const enclave = createEnclave(origin, env.fetch ?? providerFetch(TINFOIL_ID), { ...env, origin });
  const provider = createProvider({
    id: TINFOIL_ID,
    name: "Tinfoil",
    baseUrl: `${origin}/v1`,
    auth: { apiKey: envApiKeyAuth("Tinfoil", ["TINFOIL_API_KEY"]) },
    models: MODELS.map(m => modelOf(origin, m)),
    api: through(openAICompletionsApi(), enclave.fetch),
  });
  return { provider, enclave };
}
