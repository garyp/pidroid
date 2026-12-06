// PiDroid's model providers (plan 2g): the built-in factories the bundle ships, and custom OpenAI-compatible providers.
//
// Built-ins are pi-ai's own factories (`@earendil-works/pi-ai/providers/<id>`, pi-ai 1.8.0 README L243–265), one import
// each in `providers.generated.ts`, which scripts/gen-builtins.mjs writes from pi-ai's catalog (C23): every provider whose
// chat models all use an API PiDroid supports, on one https origin, with a plain env API key. A provider not listed
// there is not bundled. Every row is an ordinary row (C21); the order is the table's, alphabetical by display name, and
// display order only. Where a key may go is never decided here: Rust's built-in table (generated with
// test/fixtures/providers/builtin-table.json) holds each origin, and egress substitutes a key only toward it.
//
// Custom providers follow upstream's recommended pattern (pi-ai 1.8.0 README L1346–1405): `createProvider` with the lazy
// `openai-completions` API, `envApiKeyAuth` for a keyed provider and an auth that resolves no key for a keyless one.
import { clampThinkingLevel, createProvider, getSupportedThinkingLevels } from "@earendil-works/pi-ai/models";
import type { Models, Provider } from "@earendil-works/pi-ai/models";
import { envApiKeyAuth } from "@earendil-works/pi-ai";
import type { Model, ModelThinkingLevel } from "@earendil-works/pi-ai";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";

export { BUILTIN_FACTORIES } from "./providers.generated.ts";

/** A custom model as Rust stores it (`providers.json`); absent fields take upstream's defaults ([`customModel`]). */
export type CustomModelDef = { id: string; name?: string; contextWindow?: number; input?: ("text" | "image")[] };
/** A custom provider as Rust passes it: `id` is `custom-<name>`; `env` absent means keyless. */
export type CustomProviderDef = { id: string; name: string; baseUrl: string; env?: string; models: CustomModelDef[] };

/** upstream `modelFromJson`'s defaults for the fields PiDroid does not let the user set. */
const DEFAULT_CONTEXT_WINDOW = 128000;
const DEFAULT_MAX_TOKENS = 16384;

/**
 * A port of pi-coding-agent 1.8.0's `modelFromJson` (`dist/core/provider-composer.js` L84–117) for the subset a custom
 * model has: `name` defaults to the id, `reasoning: false`, `input: ["text"]`, zero cost, `contextWindow: 128000`,
 * `maxTokens: 16384`, `api: "openai-completions"` (the provider's API), no headers or compat. One difference, from the
 * spec's Caps table: `maxTokens` is cut to the context window, so a small local model is not asked for more output
 * than it can hold (upstream keeps 16384).
 */
export function customModel(providerId: string, baseUrl: string, m: CustomModelDef): Model<"openai-completions"> {
  const contextWindow = m.contextWindow ?? DEFAULT_CONTEXT_WINDOW;
  return {
    id: m.id,
    name: m.name ?? m.id,
    api: "openai-completions",
    provider: providerId,
    baseUrl,
    reasoning: false,
    input: m.input ?? ["text"],
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow,
    maxTokens: Math.min(DEFAULT_MAX_TOKENS, contextWindow),
  };
}

/**
 * What a keyless custom provider resolves: upstream's keyless pattern (README L1371–1374, `resolve: async () => ({ auth:
 * {} })`) fails every request in pi-ai 1.8.0 with `No API key for provider: <id>`, because `openai-completions` needs an
 * API key or a non-empty `authorization` header (`dist/api/openai-completions.js` L37–43, `getClientApiKey`). So the
 * keyless auth gives the SDK a fixed non-secret key and removes its `Authorization` header (a `null` header value is a
 * removal for the `openai` SDK's `defaultHeaders`, which `createClient` fills from the request headers, L472–504): the
 * request carries no key at all (Task 1 spike).
 */
export const KEYLESS_AUTH = Object.freeze({ apiKey: "keyless", headers: Object.freeze({ Authorization: null }) });

/**
 * A custom OpenAI-compatible provider (README L1346–1405): keyed, `envApiKeyAuth(name, [env])`, so `authContext.env`
 * answers `env` with the key's placeholder; keyless, an api-key auth that resolves configured with no key
 * ([`KEYLESS_AUTH`]) and asks no env name.
 */
export function customProvider(p: CustomProviderDef): Provider {
  const auth =
    p.env === undefined
      ? { apiKey: { name: p.name, resolve: async () => ({ auth: { ...KEYLESS_AUTH, headers: { ...KEYLESS_AUTH.headers } } }) } }
      : { apiKey: envApiKeyAuth(p.name, [p.env]) };
  return createProvider({
    id: p.id,
    name: p.name,
    baseUrl: p.baseUrl,
    auth,
    models: p.models.map(m => customModel(p.id, p.baseUrl, m)),
    api: openAICompletionsApi(),
  });
}

/** A conversation's provider, model and thinking level (pi-durable `AgentState.model` and `thinkingLevel`). */
export type AgentChoice = { provider: string; modelId: string; thinkingLevel: string };
/** A chat model as the picker lists it (pi-ai `Model`), with its provider and levels (`getSupportedThinkingLevels`). */
export type ModelInfo = { provider: string; id: string; name: string; contextWindow: number; thinkingLevels: string[] };

/**
 * pi-ai's chat models of every registered provider, in registration order (`Models.getModels()` with no provider: pi-ai
 * 1.8.0 `dist/models.d.ts` L145–151, "the unqualified ones … return chat models"), each with its provider and
 * `getSupportedThinkingLevels`. A model with a `type` other than `"chat"` is left out here too (spec C6), in case a
 * provider not built with `createProvider` lists one. Rust checks, caps and orders the list.
 */
export function chatModels(models: Models): ModelInfo[] {
  return models
    .getModels()
    .filter(m => {
      const type = (m as { type?: unknown }).type;
      return type === undefined || type === "chat";
    })
    .map(m => ({
      provider: m.provider,
      id: m.id,
      name: m.name,
      contextWindow: m.contextWindow,
      thinkingLevels: getSupportedThinkingLevels(m),
    }));
}

/**
 * The `pi.agent` change for `choice`: model `choice.modelId` of provider `choice.provider` and `clampThinkingLevel(model,
 * level)` (pi-ai: the level itself when the model supports it, else the nearest supported one above, then below). Throws
 * `UnknownModel: <id>` when pi-ai does not list that model for that provider, `invalid: bad agent choice` for a choice
 * that is not three strings.
 */
export function resolveChoice(
  models: Models,
  choice: AgentChoice,
): { model: { provider: string; modelId: string }; thinkingLevel: ModelThinkingLevel } {
  if (typeof choice?.provider !== "string" || typeof choice.modelId !== "string" || typeof choice.thinkingLevel !== "string") {
    throw new Error("invalid: bad agent choice");
  }
  const model = models.getModel(choice.provider, choice.modelId);
  if (!model) throw new Error(`UnknownModel: ${choice.modelId}`);
  return {
    model: { provider: model.provider, modelId: model.id },
    thinkingLevel: clampThinkingLevel(model, choice.thinkingLevel as ModelThinkingLevel),
  };
}
