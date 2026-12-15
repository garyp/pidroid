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
import { providerFetch, providerKey } from "pidroid:model";
import { FAILURE_PREFIX, createEnclave } from "./enclave.ts";
import type { Enclave, EnclaveEnv } from "./enclave.ts";

/** The provider's id, as `package.json` `pidroid.providers` declares it. */
export const TINFOIL_ID = "ext-tinfoil";
/** Tinfoil's inference origin: the only origin the provider reaches. */
export const TINFOIL_ORIGIN = "https://inference.tinfoil.sh";

/** One chat model of `/v1/models`: id, display name, context window (tokens), image input, and USD per million tokens. */
type TinfoilModel = { id: string; name: string; contextWindow: number; image: boolean; input: number; output: number; cacheRead?: number };

/** Tinfoil's public model list: keyless metadata, not prompt data, so it is not sent through the enclave. */
const MODELS_PATH = "/v1/models";
/** The longest id or name kept (model names are untrusted text), and the most models kept from one list. */
const MAX_TEXT = 100;
const MAX_MODELS = 200;

const isCount = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v > 0;
const isPrice = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v >= 0;
const isText = (v: unknown): v is string => typeof v === "string" && v.trim() !== "" && v.length <= MAX_TEXT;

/**
 * The chat models of a `/v1/models` body (`{ data: [...] }`): the entries with `type: "chat"`, an id, a name and a
 * context window. Any other entry, or one of the wrong shape, is dropped; a prices field that is missing or not a
 * number reads as zero. Throws when the body is not a list at all, so a refresh that got an error page fails and the
 * previous list stays.
 */
export function parseModels(body: unknown): TinfoilModel[] {
  const data = (body as { data?: unknown } | null)?.data;
  if (!Array.isArray(data)) throw new Error("Tinfoil model list: no `data` array");
  const seen = new Set<string>();
  const out: TinfoilModel[] = [];
  for (const entry of data) {
    if (out.length >= MAX_MODELS) break;
    if (entry === null || typeof entry !== "object") continue;
    const e = entry as Record<string, unknown>;
    if (e.type !== "chat" || !isText(e.id) || !isText(e.name) || !isCount(e.context_window) || seen.has(e.id)) continue;
    const pricing = (e.pricing ?? {}) as Record<string, unknown>;
    seen.add(e.id);
    out.push({
      id: e.id,
      name: e.name,
      contextWindow: e.context_window,
      image: e.multimodal === true,
      input: isPrice(pricing.inputTokenPricePer1M) ? pricing.inputTokenPricePer1M : 0,
      output: isPrice(pricing.outputTokenPricePer1M) ? pricing.outputTokenPricePer1M : 0,
      ...(isPrice(pricing.cachedInputTokenPricePer1M) ? { cacheRead: pricing.cachedInputTokenPricePer1M } : {}),
    });
  }
  return out;
}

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
 * `fetch` tagged with Tinfoil's id that, while Tinfoil's key is stored, also puts the key's placeholder in a request's
 * `authorization` header when it has none. Egress refuses a request that names a keyed provider by its tag alone on an
 * origin its key goes to, and Tinfoil's one origin is its key's; the chat requests already carry the key, so this
 * covers the attestation fetch and the model list. With no key stored the requests go out keyless.
 */
export function tinfoilFetch(tagged: typeof fetch = providerFetch(TINFOIL_ID), key: () => string | undefined = () => providerKey(TINFOIL_ID)): typeof fetch {
  return (input, init) => {
    const placeholder = key();
    if (placeholder === undefined) return tagged(input, init);
    // The headers of a `Request` input are the base; `init.headers` replaces them, as `fetch` does.
    const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
    if (!headers.has("authorization")) headers.set("authorization", `Bearer ${placeholder}`);
    return tagged(input, { ...init, headers });
  };
}

/**
 * The Tinfoil provider and its enclave client. `env` replaces parts of the client's surroundings: tests point `origin`
 * at a loopback enclave and fix the clock, the challenge and the verifier.
 */
export function createTinfoilProvider(env: Partial<EnclaveEnv> = {}): { provider: Provider; enclave: Enclave } {
  const origin = env.origin ?? TINFOIL_ORIGIN;
  const plainFetch = env.fetch ?? tinfoilFetch();
  const enclave = createEnclave(origin, plainFetch, { ...env, origin });
  // The list is public: a plain GET, never the enclave fetch (which refuses bodyless requests). Tinfoil needs no key for
  // it, but egress needs the key's placeholder on it once a key is stored (`tinfoilFetch`). `refreshModelsAuth:
  // "configured"` runs the refresh once the provider has a key, so the list appears with the key, as every provider's
  // models do; pi-ai keeps the previous list when a refresh throws.
  const fetchModels = async ({ signal }: { signal: AbortSignal }): Promise<Model<"openai-completions">[]> => {
    const response = await plainFetch(`${origin}${MODELS_PATH}`, { method: "GET", headers: { accept: "application/json" }, signal });
    if (!response.ok) throw new Error(`Tinfoil model list: HTTP ${response.status}`);
    return parseModels(await response.json()).map(m => modelOf(origin, m));
  };
  const created = createProvider({
    id: TINFOIL_ID,
    name: "Tinfoil",
    baseUrl: `${origin}/v1`,
    auth: { apiKey: envApiKeyAuth("Tinfoil", ["TINFOIL_API_KEY"]) },
    models: [],
    fetchModels,
    api: through(openAICompletionsApi(), enclave.fetch),
  });
  // `createProvider` takes no `refreshModelsAuth`: set it on the provider it returns.
  const provider: Provider = { ...created, refreshModelsAuth: "configured" };
  return { provider, enclave };
}
