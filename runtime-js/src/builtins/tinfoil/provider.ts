// Tinfoil's model provider: OpenAI chat completions and decisions to Tinfoil's inference origin, through the enclave client
// (enclave.ts), which verifies the enclave and seals every request body.
//
// Built as upstream's README (pi-ai 1.8.0, "Custom Providers", `createProvider`) recommends: `createProvider` with
// `openAICompletionsApi()` and `envApiKeyAuth`, which resolves the stored credential (here the key's placeholder:
// egress swaps in the real key for `https://inference.tinfoil.sh` only). pi-ai passes `options.fetch` to the OpenAI
// client (`dist/api/openai-completions.js`, `createClient`), so every chat request, and the SDK's retries, go through
// the enclave client's fetch; the provider sets it on every call and ignores any other. Decision models are classifier models on
// pi-ai's `openai-decisions` API (`dist/api/openai-decisions.js`), whose `classify` takes `options.fetch` the same way.
import { createAssistantMessageEventStream, envApiKeyAuth } from "@earendil-works/pi-ai";
import type { AssistantMessageEventStream, ClassifierModel, Model, ProviderStreams, TranscriptContext } from "@earendil-works/pi-ai";
import { createProvider } from "@earendil-works/pi-ai/models";
import type { Provider } from "@earendil-works/pi-ai/models";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { openAIDecisionsApi } from "@earendil-works/pi-ai/api/openai-decisions.lazy";
import { providerFetch, providerKey } from "pidroid:model";
import { FAILURE_PREFIX, UNCHECKED_PREFIX, createEnclave } from "./enclave.ts";
import type { Enclave, EnclaveEnv } from "./enclave.ts";

/** The provider's id, as `package.json` `pidroid.providers` declares it. */
export const TINFOIL_ID = "ext-tinfoil";
/** Tinfoil's inference origin: the only origin the provider reaches. */
export const TINFOIL_ORIGIN = "https://inference.tinfoil.sh";

/**
 * How a Tinfoil model takes thinking, from its `/v1/models` entry: `efforts` are `supported_efforts` (`none` turns
 * thinking off), `effortMap` renames pi's levels to Tinfoil's, and `enable` / `disable` are the `chat_template_kwargs` the
 * entry's `reasoning_params` gives for chat completions (`"$EFFORT"` stands for the chosen effort). A model with no
 * `reasoning_params` has no switch: it thinks as it does, and takes `reasoning_effort` only if its efforts are OpenAI's.
 */
type TinfoilThinking = {
  efforts: string[];
  effortMap: Record<string, string>;
  enable?: Record<string, unknown>;
  disable?: Record<string, unknown>;
};

/** One decision model of `/v1/models`: id, display name, context window (tokens), image input and USD per million tokens. */
type TinfoilDecision = { id: string; name: string; contextWindow: number; image: boolean; input: number; output: number; cacheRead?: number };

/** One chat model of `/v1/models`: id, display name, context window (tokens), image input, USD per million tokens, and thinking (absent: the model does not think). */
type TinfoilModel = { id: string; name: string; contextWindow: number; image: boolean; tools: boolean; input: number; output: number; cacheRead?: number; thinking?: TinfoilThinking };

/** Tinfoil's public model list: keyless metadata, not prompt data, so it is not sent through the enclave. */
const MODELS_PATH = "/v1/models";
/** The endpoint the provider's chat requests use. */
const CHAT_ENDPOINT = "/v1/chat/completions";
/** The endpoint decision models take. */
const DECISIONS_ENDPOINT = "/v1/decisions";
/** The longest id or name kept (model names are untrusted text), and the most models kept from one list. */
const MAX_TEXT = 100;
const MAX_MODELS = 200;

const isCount = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v > 0;
const isPrice = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v >= 0;
const isText = (v: unknown): v is string => typeof v === "string" && v.trim() !== "" && v.length <= MAX_TEXT;
const isRecord = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);

/** `entry`'s thinking, or undefined when it does not think. Untrusted fields of the wrong shape read as absent. */
function thinkingOf(entry: Record<string, unknown>): TinfoilThinking | undefined {
  if (entry.reasoning !== true) return undefined;
  const efforts = Array.isArray(entry.supported_efforts) ? entry.supported_efforts.filter(isText) : [];
  const params = isRecord(entry.reasoning_params) ? entry.reasoning_params : {};
  const effortMap: Record<string, string> = {};
  if (isRecord(params.effort_map)) for (const [level, effort] of Object.entries(params.effort_map)) if (isText(effort)) effortMap[level] = effort;
  const chat = isRecord(params.params) && isRecord(params.params["/v1/chat/completions"]) ? params.params["/v1/chat/completions"] : {};
  return {
    efforts,
    effortMap,
    ...(isRecord(chat.enable) && isRecord(chat.enable.chat_template_kwargs) ? { enable: chat.enable.chat_template_kwargs } : {}),
    ...(isRecord(chat.disable) && isRecord(chat.disable.chat_template_kwargs) ? { disable: chat.disable.chat_template_kwargs } : {}),
  };
}

/** What every kept `/v1/models` entry has: id, shown name, context window and its raw entry. */
type Listed = { e: Record<string, unknown>; id: string; name: string; contextWindow: number };

/**
 * The entries of a `/v1/models` body (`{ data: [...] }`) of `type`, each with an id, a name, a context window and (when it
 * names its endpoints) `endpoint` among them. Any other entry, or one of the wrong shape, is dropped. Throws when the body
 * is not a list at all, so a refresh that got an error page fails and the previous list stays.
 */
function listedOf(body: unknown, type: string, endpoint: string): Listed[] {
  const data = (body as { data?: unknown } | null)?.data;
  if (!Array.isArray(data)) throw new Error("Tinfoil model list: no `data` array");
  const seen = new Set<string>();
  const out: Listed[] = [];
  for (const entry of data) {
    if (out.length >= MAX_MODELS) break;
    if (!isRecord(entry)) continue;
    // A model whose `endpoints` lack the endpoint cannot be reached by this provider; a missing or empty list is trusted.
    if (Array.isArray(entry.endpoints) && entry.endpoints.length > 0 && !entry.endpoints.includes(endpoint)) continue;
    if (entry.type !== type || !isText(entry.id) || !isText(entry.name) || !isCount(entry.context_window) || seen.has(entry.id)) continue;
    // pi-ai's models have no flag for an experimental model, so the name says it; the cap applies to the shown name.
    const name = entry.experimental === true ? `${entry.name} (experimental)` : entry.name;
    if (name.length > MAX_TEXT) continue;
    seen.add(entry.id);
    out.push({ e: entry, id: entry.id, name, contextWindow: entry.context_window });
  }
  return out;
}

/**
 * `e`'s prices in USD per million tokens; a field that is missing or not a number reads as zero. pi-ai's cost has no
 * per-request price, so `requestPrice` is not part of the cost it reports.
 */
function pricesOf(e: Record<string, unknown>): { input: number; output: number; cacheRead?: number } {
  const pricing = (e.pricing ?? {}) as Record<string, unknown>;
  return {
    input: isPrice(pricing.inputTokenPricePer1M) ? pricing.inputTokenPricePer1M : 0,
    output: isPrice(pricing.outputTokenPricePer1M) ? pricing.outputTokenPricePer1M : 0,
    ...(isPrice(pricing.cachedInputTokenPricePer1M) ? { cacheRead: pricing.cachedInputTokenPricePer1M } : {}),
  };
}

/** The USD a `/v1/models` body names for each chat request that searches the web (its `websearch` entry), or zero. */
export function parseSearchPrice(body: unknown): number {
  const data = isRecord(body) && Array.isArray(body.data) ? body.data : [];
  const entry = data.find((e): e is Record<string, unknown> => isRecord(e) && e.id === "websearch");
  const price = isRecord(entry?.pricing) ? entry.pricing.requestPrice : undefined;
  return isPrice(price) ? price : 0;
}

/** The chat models of a `/v1/models` body: the entries with `type: "chat"`. */
export function parseModels(body: unknown): TinfoilModel[] {
  return listedOf(body, "chat", CHAT_ENDPOINT).map(({ e, id, name, contextWindow }) => {
    const thinking = thinkingOf(e);
    return { id, name, contextWindow, image: e.multimodal === true, tools: e.tool_calling !== false, ...pricesOf(e), ...(thinking !== undefined ? { thinking } : {}) };
  });
}

/** The decision models of a `/v1/models` body: the entries with `type: "decision"`, which take `/v1/decisions`. */
export function parseDecisionModels(body: unknown): TinfoilDecision[] {
  return listedOf(body, "decision", DECISIONS_ENDPOINT).map(({ e, id, name, contextWindow }) => ({ id, name, contextWindow, image: e.multimodal === true, ...pricesOf(e) }));
}

/** pi's thinking levels, lowest first. */
const LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;

/** The `$EFFORT` placeholder of `reasoning_params`: the effort pi chose, mapped to Tinfoil's. */
const EFFORT = "$EFFORT";

type KwargValue = string | number | boolean | null | { $var: "thinking.enabled" | "thinking.effort"; omitWhenOff?: boolean };

/**
 * The pi-ai model settings for how `t` takes thinking (pi-ai 1.8.0 `dist/api/openai-completions.js`, `chat-template`
 * thinking format and `thinkingLevelMap`). A level Tinfoil's efforts do not include is `null`, which pi's picker leaves
 * out. `off` is offered only when the request can turn thinking off: a boolean the `disable` template flips, or an
 * effort of `none`. A model whose levels the request cannot express is not a reasoning model here: pi would offer
 * levels that change nothing.
 */
function thinkingSettings(t: TinfoilThinking): Pick<Model<"openai-completions">, "reasoning" | "thinkingLevelMap" | "compat"> {
  // No efforts listed means every level is offered (a plain on/off switch).
  const offers = (effort: string): boolean => t.efforts.length === 0 || t.efforts.includes(effort);
  const levelsWith = (off: string | null): Record<string, string | null> => {
    const map: Record<string, string | null> = { off };
    for (const level of LEVELS.slice(1)) {
      const effort = t.effortMap[level] ?? level;
      map[level] = offers(effort) ? effort : null;
    }
    return map;
  };
  if (t.enable === undefined) {
    // No switch to send. OpenAI's efforts go as `reasoning_effort`; any other model's efforts have no known field.
    const openai = t.efforts.length > 0 && t.efforts.every(e => ["none", "minimal", "low", "medium", "high"].includes(e));
    if (!openai) return { reasoning: false };
    return {
      reasoning: true,
      thinkingLevelMap: levelsWith(t.efforts.includes("none") ? "none" : null),
      compat: { thinkingFormat: "openai", supportsReasoningEffort: true },
    };
  }
  // A boolean `enable` and `disable` give opposite values is pi's on/off. The effort placeholder takes the chosen effort,
  // and at off the `disable` template's value for it, else `none` if Tinfoil lists that effort and no boolean turns
  // thinking off, else it is left out. Anything the template says that a request cannot follow at off (a boolean with no
  // opposite, a different constant, a key only `disable` has) means thinking cannot be turned off.
  const kwargs: Record<string, KwargValue> = {};
  const hasBooleanPair = Object.entries(t.enable).some(([key, value]) => typeof value === "boolean" && t.disable?.[key] === !value);
  let canDisable = hasBooleanPair;
  let offEffort = "none";
  let inexpressible = Object.keys(t.disable ?? {}).some(key => !(key in t.enable!));
  for (const [key, value] of Object.entries(t.enable)) {
    const off = t.disable?.[key];
    if (value === EFFORT) {
      if (typeof off === "string") {
        kwargs[key] = { $var: "thinking.effort" };
        offEffort = off;
        canDisable = true;
      } else if (off === undefined && !hasBooleanPair && t.efforts.includes("none")) {
        kwargs[key] = { $var: "thinking.effort" };
        canDisable = true;
      } else if (off === undefined) kwargs[key] = { $var: "thinking.effort", omitWhenOff: true };
      else inexpressible = true;
    } else if (typeof value === "boolean") {
      if (off === !value) kwargs[key] = { $var: "thinking.enabled" };
      else inexpressible = true;
    } else if (value === null || typeof value === "string" || typeof value === "number") {
      if (off !== undefined && off !== value) inexpressible = true;
      kwargs[key] = value;
    }
  }
  return {
    reasoning: true,
    thinkingLevelMap: levelsWith(canDisable && !inexpressible ? offEffort : null),
    compat: { thinkingFormat: "chat-template", chatTemplateKwargs: kwargs },
  };
}

/** `m` as a pi-ai classifier model (pi-ai's `openai-decisions` API: `POST <baseUrl>/decisions`). */
function decisionModelOf(origin: string, m: TinfoilDecision): ClassifierModel<"openai-decisions"> {
  return {
    type: "classifier",
    id: m.id,
    name: m.name,
    api: "openai-decisions",
    provider: TINFOIL_ID,
    baseUrl: `${origin}/v1`,
    input: m.image ? ["text", "image"] : ["text"],
    cost: { input: m.input, output: m.output, cacheRead: m.cacheRead ?? 0, cacheWrite: 0 },
    contextWindow: m.contextWindow,
  };
}

/**
 * A chat model as the provider lists it, with what `/v1/models` says that pi-ai's `Model` has no field for. It is on the
 * model, not beside the list, because pi-ai stores the models and gives them back in a later run before any fetch.
 */
type ListedModel = Model<"openai-completions"> & {
  /** Tinfoil says the model cannot call tools. */
  toolless?: true;
  /** The USD Tinfoil charges for a chat request that searches the web, when it names a price. */
  searchPrice?: number;
};

/** `m` as a pi-ai model. `/v1/models` names no output limit: the context window is the ceiling. */
function modelOf(origin: string, m: TinfoilModel, searchPrice: number): ListedModel {
  const { compat, ...thinking }: Partial<ReturnType<typeof thinkingSettings>> = m.thinking !== undefined ? thinkingSettings(m.thinking) : {};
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
    // pi-ai caps each request at the room the conversation leaves in the window (`clampMaxTokensToContext`).
    maxTokens: m.contextWindow,
    ...thinking,
    // pi-ai sends the conversation's session id as `prompt_cache_key`, which Tinfoil's router uses to send a conversation's
    // requests to the enclave that holds its cached prefix (docs.tinfoil.sh/sdk/prompt-caching.md, "Routing").
    compat: { ...compat, promptCacheKeyMode: "enabled" },
    ...(m.tools ? {} : { toolless: true }),
    ...(searchPrice > 0 ? { searchPrice } : {}),
  };
}

/**
 * `message` cut to start at the enclave client's own prefix, if it has one: the OpenAI SDK prefixes a failed fetch with
 * "Connection error.", which says nothing the user needs.
 */
function fromPrefix(message: string): string {
  const at = [FAILURE_PREFIX, UNCHECKED_PREFIX].map(p => message.indexOf(p)).filter(i => i >= 0);
  return at.length === 0 ? message : message.slice(Math.min(...at));
}

/** `source`'s events, with a failed request's message cut by {@link fromPrefix}. */
function trimmed(source: AssistantMessageEventStream): AssistantMessageEventStream {
  const out = createAssistantMessageEventStream();
  void (async () => {
    try {
      for await (const event of source) {
        if (event.type === "error" && event.error.errorMessage !== undefined) event.error.errorMessage = fromPrefix(event.error.errorMessage);
        out.push(event);
      }
    } finally {
      out.end();
    }
  })();
  return out;
}

/** `result` of a classify call with a failure's message cut by {@link fromPrefix}, as {@link trimmed} does for chat. */
function withoutNoise<T extends { errorMessage?: string }>(result: T): T {
  if (result.errorMessage !== undefined) result.errorMessage = fromPrefix(result.errorMessage);
  return result;
}

/**
 * A source of the runtime's `user_cache_secret`: one random value, made on first use and kept in memory. Tinfoil's router
 * shares cached prompt prefixes only between requests of the same key and secret, so cache-hit timing tells other users
 * of the key nothing about this runtime's prompts. Upstream's router client adds one the same way, but an enclave client
 * leaves it to its caller (docs.tinfoil.sh/sdk/prompt-caching.md, "Configuring the secret"). It must not be logged.
 */
function cacheSecretSource(): () => string {
  let secret: string | undefined;
  return () => (secret ??= Array.from(crypto.getRandomValues(new Uint8Array(32)), b => b.toString(16).padStart(2, "0")).join(""));
}

/**
 * `streams` with `fetch` set on every call, the cache secret in every request body, and the tools left out of a request to
 * a `toolless` model ({@link ListedModel}), so the conversation continues without them.
 */
function through(streams: ProviderStreams, fetchImpl: typeof fetch, cacheSecret: () => string): ProviderStreams {
  // The transcript declares tools on its system messages.
  const without = (model: object, context: TranscriptContext): TranscriptContext => {
    if ((model as Partial<ListedModel>).toolless !== true) return context;
    const messages = context.messages.map(m => {
      if (m.role !== "system" || (m.toolsAdded === undefined && m.toolsRemoved === undefined)) return m;
      const { toolsAdded: _added, toolsRemoved: _removed, ...rest } = m;
      return rest;
    });
    return { ...context, messages };
  };
  // The secret goes in after the caller's own payload hook, which so never sees it.
  type OnPayload = NonNullable<Parameters<ProviderStreams["stream"]>[2]>["onPayload"];
  const withSecret = (inner: OnPayload): NonNullable<OnPayload> => async (payload, model) => ({
    ...((await inner?.(payload, model)) ?? payload) as Record<string, unknown>,
    user_cache_secret: cacheSecret(),
  });
  return {
    stream: (model, context, options) => trimmed(streams.stream(model, without(model, context), { ...options, onPayload: withSecret(options?.onPayload), fetch: fetchImpl })),
    streamSimple: (model, context, options) => trimmed(streams.streamSimple(model, without(model, context), { ...options, onPayload: withSecret(options?.onPayload), fetch: fetchImpl })),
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
 * The Tinfoil provider and its enclave client. Tests point `env` at a loopback enclave. `fetch` is the tagged fetch every
 * Tinfoil request goes through, and `chatModels()` the chat models of the list restored or fetched last (empty before the
 * first). `searchPrice()` is that list's [`parseSearchPrice`].
 */
export function createTinfoilProvider(env: Partial<Omit<EnclaveEnv, "trust">> = {}): {
  provider: Provider;
  enclave: Enclave;
  fetch: typeof fetch;
  chatModels: () => Model<"openai-completions">[];
  searchPrice: () => number;
  /** The `user_cache_secret` of every chat request. */
  cacheSecret: () => string;
} {
  const origin = env.origin ?? TINFOIL_ORIGIN;
  const plainFetch = env.fetch ?? tinfoilFetch();
  const enclave = createEnclave(origin, plainFetch);
  const cacheSecret = cacheSecretSource();
  // The list is public: a plain GET, never the enclave fetch (which refuses bodyless requests). Tinfoil needs no key for
  // it, but egress needs the key's placeholder on it once a key is stored (`tinfoilFetch`). `refreshModelsAuth:
  // "configured"` runs the refresh once the provider has a key, so the list appears with the key, as every provider's
  // models do; pi-ai keeps the previous list when a refresh throws.
  const fetchModels = async ({ signal }: { signal: AbortSignal }): Promise<(Model<"openai-completions"> | ClassifierModel<"openai-decisions">)[]> => {
    const response = await plainFetch(`${origin}${MODELS_PATH}`, { method: "GET", headers: { accept: "application/json" }, signal });
    if (!response.ok) throw new Error(`Tinfoil model list: HTTP ${response.status}`);
    const body: unknown = await response.json();
    const searchPrice = parseSearchPrice(body);
    return [...parseModels(body).map(m => modelOf(origin, m, searchPrice)), ...parseDecisionModels(body).map(m => decisionModelOf(origin, m))];
  };
  // A decision request carries the conversation's state, so it is sealed to the attested enclave like a chat request.
  const decisions = openAIDecisionsApi();
  const created = createProvider({
    id: TINFOIL_ID,
    name: "Tinfoil",
    baseUrl: `${origin}/v1`,
    auth: { apiKey: envApiKeyAuth("Tinfoil", ["TINFOIL_API_KEY"]) },
    models: [],
    fetchModels,
    api: through(openAICompletionsApi(), enclave.fetch, cacheSecret),
    classifiers: { "openai-decisions": { classify: async (model, context, options) => withoutNoise(await decisions.classify(model, context, { ...options, fetch: enclave.fetch })) } },
  });
  // `createProvider` takes no `refreshModelsAuth`: set it on the provider it returns.
  const provider: Provider = { ...created, refreshModelsAuth: "configured" };
  const chatModels = (): ListedModel[] => [...(created.getModels() as readonly ListedModel[])];
  return { provider, enclave, fetch: plainFetch, chatModels, searchPrice: () => chatModels()[0]?.searchPrice ?? 0, cacheSecret };
}
