// NEAR AI's model provider: OpenAI chat completions to NEAR AI Cloud's gateway, through the gateway client
// (gateway.ts), which verifies the model deployment and encrypts every request to it.
//
// Built as upstream's README (pi-ai 1.8.0, "Custom Providers", `createProvider`) recommends, and as the Tinfoil
// provider is: `createProvider` with `openAICompletionsApi()` and `envApiKeyAuth`; pi-ai passes `options.fetch` to the
// OpenAI client, so every chat request, and the SDK's retries, go through the gateway client's fetch.
import { createAssistantMessageEventStream, envApiKeyAuth } from "@earendil-works/pi-ai";
import type { AssistantMessageEventStream, Model, ProviderStreams } from "@earendil-works/pi-ai";
import { createProvider } from "@earendil-works/pi-ai/models";
import type { Provider } from "@earendil-works/pi-ai/models";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { providerFetch } from "pidroid:model";
import { NEAR_AI_ID } from "./fetch.ts";
import { NEAR_AI_ORIGIN, REPLY_PREFIX, VERIFICATION_PREFIX, createGateway } from "./gateway.ts";
import type { Gateway, GatewayEnv } from "./gateway.ts";

export { NEAR_AI_ID, NEAR_AI_ORIGIN };

/** NEAR AI's public model catalog: keyless metadata, not prompt data, so it is not encrypted. */
const CATALOG_PATH = "/v1/model/list";
/** The longest id or name kept (model names are untrusted text), and the most models kept from one list. */
const MAX_TEXT = 100;
const MAX_MODELS = 100;
/** The output cap of a request when the catalog names none. */
const MAX_TOKENS = 16384;

const isText = (v: unknown): v is string => typeof v === "string" && v.trim() !== "" && v.length <= MAX_TEXT;
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v > 0;

/** One chat model of the catalog. `price*` are USD per million tokens. */
export type CatalogModel = {
  id: string;
  name: string;
  contextWindow: number;
  maxTokens: number;
  image: boolean;
  input: number;
  output: number;
  cacheRead: number;
};

/** USD per million tokens of a catalog price (`{ amount, scale }`: `amount / 10^scale` per token). */
function perMillion(price: unknown): number {
  const p = price as { amount?: unknown; scale?: unknown } | null | undefined;
  if (typeof p?.amount !== "number" || typeof p.scale !== "number" || !Number.isFinite(p.amount) || p.amount < 0) return 0;
  return (p.amount * 1e6) / 10 ** p.scale;
}

/**
 * The text chat models of a `GET /v1/model/list` body that NEAR AI can attest (`attestationSupported`, served on its own
 * GPUs: `providerType` `vllm`): text in, text out, with a feature list (embedding, rerank, speech and image models have
 * none or other modalities). Any other entry, or one of the wrong shape, is dropped. Throws when the body is not a list,
 * so a refresh that got an error page fails and the previous list stays.
 */
export function parseCatalog(body: unknown): CatalogModel[] {
  const models = (body as { models?: unknown } | null)?.models;
  if (!Array.isArray(models)) throw new Error("NEAR AI model list: no `models` array");
  const seen = new Set<string>();
  const out: CatalogModel[] = [];
  for (const entry of models) {
    if (out.length >= MAX_MODELS) break;
    if (entry === null || typeof entry !== "object") continue;
    const e = entry as Record<string, unknown>;
    const meta = (e.metadata ?? {}) as Record<string, unknown>;
    const arch = (meta.architecture ?? {}) as { inputModalities?: unknown; outputModalities?: unknown };
    const inputs = Array.isArray(arch.inputModalities) ? arch.inputModalities : [];
    const outputs = Array.isArray(arch.outputModalities) ? arch.outputModalities : [];
    if (!isText(e.modelId) || seen.has(e.modelId)) continue;
    if (meta.attestationSupported !== true || meta.providerType !== "vllm") continue;
    if (!inputs.includes("text") || outputs.length !== 1 || outputs[0] !== "text" || !Array.isArray(meta.supportedFeatures)) continue;
    if (!isText(meta.modelDisplayName) || !isCount(meta.contextLength)) continue;
    seen.add(e.modelId);
    out.push({
      id: e.modelId,
      name: meta.modelDisplayName,
      contextWindow: meta.contextLength,
      maxTokens: Math.min(isCount(meta.maxOutputLength) ? meta.maxOutputLength : MAX_TOKENS, MAX_TOKENS, meta.contextLength),
      image: inputs.includes("image"),
      input: perMillion(e.inputCostPerToken),
      output: perMillion(e.outputCostPerToken),
      cacheRead: perMillion(e.cacheReadCostPerToken),
    });
  }
  return out;
}

/**
 * Whether an attestation report body (`GET /v1/attestation/report`) carries an Ed25519 model key. Presence only: the
 * report is not verified here (a listing must not cost a quote verification per model); the key a request is encrypted to
 * comes from a verified report, and a model whose verified report has none is refused then.
 */
export function carriesModelKey(body: unknown): boolean {
  const reports = (body as { model_attestations?: unknown } | null)?.model_attestations;
  return (
    Array.isArray(reports) &&
    reports.some(r => {
      const x = r as { signing_algo?: unknown; signing_public_key?: unknown } | null;
      return x?.signing_algo === "ed25519" && typeof x.signing_public_key === "string" && /^[0-9a-f]{64}$/i.test(x.signing_public_key);
    })
  );
}

/** `m` as a pi-ai model. `reasoning` is false: the models take their thinking switches in ways pi-ai's completions API does not send. */
function modelOf(origin: string, m: CatalogModel): Model<"openai-completions"> {
  return {
    id: m.id,
    name: m.name,
    api: "openai-completions",
    provider: NEAR_AI_ID,
    baseUrl: `${origin}/v1`,
    reasoning: false,
    input: m.image ? ["text", "image"] : ["text"],
    cost: { input: m.input, output: m.output, cacheRead: m.cacheRead, cacheWrite: 0 },
    contextWindow: m.contextWindow,
    maxTokens: m.maxTokens,
  };
}

/**
 * `source`'s events, with a failed request's message cut to start at one of the failure prefixes: the OpenAI SDK
 * prefixes a failed fetch with "Connection error.", which says nothing the user needs.
 */
function trimmed(source: AssistantMessageEventStream): AssistantMessageEventStream {
  const out = createAssistantMessageEventStream();
  void (async () => {
    try {
      for await (const event of source) {
        if (event.type === "error") {
          const message = event.error.errorMessage ?? "";
          const at = [VERIFICATION_PREFIX, REPLY_PREFIX].map(p => message.indexOf(p)).filter(i => i > 0);
          if (at.length > 0) event.error.errorMessage = message.slice(Math.min(...at));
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
 * The NEAR AI provider and its gateway client. `env` replaces parts of the client's surroundings: tests point `origin`
 * at a loopback gateway and fix the clock and the report source.
 */
export function createNearAiProvider(env: Partial<GatewayEnv> = {}): { provider: Provider; gateway: Gateway } {
  const origin = env.origin ?? NEAR_AI_ORIGIN;
  const plainFetch = env.fetch ?? providerFetch(NEAR_AI_ID);
  const gateway = createGateway(origin, plainFetch, { ...env, origin });
  // The catalog and the report probes are public and keyless: tagged plain GETs, never the gateway client's fetch (which
  // refuses anything but encrypted chat requests) and never a key. `refreshModelsAuth: "configured"` runs the refresh
  // once the provider has a key (it needs none), so the list appears with the key, as every provider's models do;
  // pi-ai keeps the previous list when a refresh throws.
  const probed = new Map<string, boolean>();
  const fetchModels = async ({ signal }: { signal: AbortSignal }): Promise<Model<"openai-completions">[]> => {
    const response = await plainFetch(`${origin}${CATALOG_PATH}`, { method: "GET", headers: { accept: "application/json" }, signal });
    if (!response.ok) throw new Error(`NEAR AI model list: HTTP ${response.status}`);
    const candidates = parseCatalog(await response.json());
    // A model's probe result is kept for the runtime's life: only ids not seen before are probed.
    const keyed = await Promise.all(
      candidates.map(async m => {
        const known = probed.get(m.id);
        if (known !== undefined) return known ? m : undefined;
        try {
          const nonce = Array.from(crypto.getRandomValues(new Uint8Array(32)), b => b.toString(16).padStart(2, "0")).join("");
          const url = `${origin}/v1/attestation/report?model=${encodeURIComponent(m.id)}&provider=near&nonce=${nonce}&include_tls_fingerprint=false&signing_algo=ed25519`;
          const report = await plainFetch(url, { method: "GET", headers: { accept: "application/json", "x-no-aliasing": "true" }, signal });
          const keyedModel = report.ok && carriesModelKey(await report.json());
          probed.set(m.id, keyedModel);
          return keyedModel ? m : undefined;
        } catch {
          // A failed probe is not remembered: the next refresh asks again.
          return undefined;
        }
      }),
    );
    return keyed.filter((m): m is CatalogModel => m !== undefined).map(m => modelOf(origin, m));
  };
  const created = createProvider({
    id: NEAR_AI_ID,
    name: "NEAR AI",
    baseUrl: `${origin}/v1`,
    auth: { apiKey: envApiKeyAuth("NEAR AI", ["NEARAI_API_KEY"]) },
    models: [],
    fetchModels,
    api: through(openAICompletionsApi(), gateway.fetch),
  });
  // `createProvider` takes no `refreshModelsAuth`: set it on the provider it returns.
  const provider: Provider = { ...created, refreshModelsAuth: "configured" };
  return { provider, gateway };
}
