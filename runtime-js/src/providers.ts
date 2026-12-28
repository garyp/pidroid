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
import { clampThinkingLevel, createModels, createProvider, getSupportedThinkingLevels } from "@earendil-works/pi-ai/models";
import type { Models, MutableModels, Provider } from "@earendil-works/pi-ai/models";
import { envApiKeyAuth } from "@earendil-works/pi-ai";
import type { Credential, CredentialStore, Model, ModelThinkingLevel, ModelsStore, ModelsStoreEntry } from "@earendil-works/pi-ai";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";

import { BUILTIN_FACTORIES } from "./providers.generated.ts";

export { BUILTIN_FACTORIES };

/** A custom model as Rust stores it (`providers.json`); absent fields take upstream's defaults ([`customModel`]). */
export type CustomModelDef = { id: string; name?: string; contextWindow?: number; input?: ("text" | "image")[] };
/** A custom provider as Rust passes it: `id` is `custom-<name>`; `env` absent means keyless. */
export type CustomProviderDef = { id: string; name: string; baseUrl: string; env?: string; models: CustomModelDef[] };

/**
 * The header every custom model carries, naming its provider (Phase 2i): egress attributes a request to a provider by
 * this tag, not by address. pi-ai sends model headers on every chat, classifier and image request (`dist/models.js`
 * L355–361 `getAuth`, L450 `applyAuth`); provider-level headers are never sent (L605).
 */
export const PROVIDER_TAG = "x-pidroid-provider";

/** upstream `modelFromJson`'s defaults for the fields PiDroid does not let the user set. */
const DEFAULT_CONTEXT_WINDOW = 128000;
const DEFAULT_MAX_TOKENS = 16384;

/**
 * A port of pi-coding-agent 1.8.0's `modelFromJson` (`dist/core/provider-composer.js` L84–117) for the subset a custom
 * model has: `name` defaults to the id, `reasoning: false`, `input: ["text"]`, zero cost, `contextWindow: 128000`,
 * `maxTokens: 16384`, `api: "openai-completions"` (the provider's API), no compat. Two differences: `headers` is
 * `{ [PROVIDER_TAG]: providerId }` (upstream's `modelFromJson` sets headers only from the model's own config; README
 * L1456 documents per-model `headers`), and, from the spec's Caps table, `maxTokens` is cut to the context window, so a small local model is not
 * asked for more output than it can hold (upstream keeps 16384).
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
    headers: { [PROVIDER_TAG]: providerId },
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
 * A custom OpenAI-compatible provider (README L1346–1405): keyed, `envApiKeyAuth(name, [env])`, which returns the
 * provider's stored credential first (`dist/auth/helpers.js` L16–19), so the key's placeholder reaches it through
 * [`ProviderSet`]'s credential store (`authContext.env` answers nothing); keyless, an api-key auth that resolves
 * configured with no key ([`KEYLESS_AUTH`]) and asks no env name.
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

/**
 * One provider as Rust's boot config and `setProviders` list it (Rust `Registry::boot_providers`): every shipped
 * built-in, and every saved custom provider with its `name`, `baseUrl` and `models`. `env` and `placeholder`
 * (`pidroid-secret:provider-<id>`) are there only while the provider's key is stored; a custom provider that takes a
 * key has its `env` even while none is stored, so it fails its requests rather than send none.
 */
export type BootProvider = {
  id: string;
  kind: "builtin" | "custom" | "extension";
  /** An `extension` entry: the extension (installed or built-in) whose exported `Provider` has this id. */
  ext?: string;
  env?: string;
  placeholder?: string;
  /** How the placeholder reaches pi-ai (C19): an OpenRouter-style key, or a sign-in's token (stub OAuth flows). Absent: `api_key`. */
  credential?: "api_key" | "oauth";
  baseUrl?: string;
  name?: string;
  models?: CustomModelDef[];
};

/**
 * Whether `v` has the shape of a pi-ai `Provider` (`dist/models.d.ts` `Provider`): an id and name, an auth and a
 * `getModels` function. An extension's entry may export any number of them next to its one Durable extension.
 */
export function isProvider(v: unknown): v is Provider {
  if (v === null || typeof v !== "object") return false;
  const p = v as Record<string, unknown>;
  return typeof p.id === "string" && typeof p.name === "string" && typeof p.getModels === "function" && p.auth !== null && typeof p.auth === "object";
}

/**
 * `provider` as registered under `id`: pi-ai resolves a credential by `provider.id` at call time and routes a model by
 * its `provider` field (`dist/auth/resolve.js`, `dist/models.js` `getAuth`), so an extension's object is not trusted
 * with either. The wrapper reports `id` whatever the object says, and every model list it returns is cut to the models
 * whose `provider` is `id`; every other member is the object's own, called on it.
 */
function pinnedProvider(id: string, provider: Provider): Provider {
  const only = <M extends { provider: string }>(models: readonly M[]): readonly M[] => models.filter(m => m.provider === id);
  const filtered = new Set<PropertyKey>(["getModels", "getAllModels", "filterModels", "filterAllModels"]);
  return new Proxy(provider, {
    get(target, key) {
      if (key === "id") return id;
      const value = Reflect.get(target, key, target);
      if (typeof value !== "function") return value;
      if (filtered.has(key)) {
        const isFilter = key === "filterModels" || key === "filterAllModels";
        return (...args: unknown[]) => {
          if (isFilter) args[0] = only(args[0] as readonly { provider: string }[]);
          return only((value as (...a: unknown[]) => readonly { provider: string }[]).apply(target, args));
        };
      }
      return value.bind(target);
    },
  });
}

/** The prefix every extension provider's id carries (Rust's manifest check enforces it too). */
const EXT_PROVIDER_PREFIX = "ext-";

/** Why the credential store refuses a write: keys are Rust's (`set_provider_key`), never pi-ai's. */
const READ_ONLY = "read-only: provider keys are stored in Settings → Providers";

/** The pauses before each further try of a model refresh that failed. */
const RETRY_DELAYS_MS: readonly number[] = [1_000, 2_000, 4_000, 8_000];
/** How long one try of a model refresh may take: a request the network swallowed would otherwise keep the next try away. */
const REFRESH_TIMEOUT_MS = 20_000;
/** How often a wait for a model looks for it: pi-ai reports the end of a refresh, not the stored list it restores first. */
const LISTED_POLL_MS = 50;

/** Resolves after `ms`, or at once when `signal` aborts. */
function pause(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise(resolve => {
    if (signal.aborted) return resolve();
    const end = (): void => {
      clearTimeout(timer);
      signal.removeEventListener("abort", end);
      resolve();
    };
    const timer = setTimeout(end, ms);
    signal.addEventListener("abort", end);
  });
}

/**
 * `store`, with each list kept beside its provider's base URL (`baseUrl`, by provider id) and read back only while the
 * provider still has that one: the stored models carry the address requests go to, and an app or extension update may
 * have changed it.
 */
function sameAddressStore(store: ModelsStore, baseUrl: (id: string) => string | undefined): ModelsStore {
  return {
    read: async (id, options) => {
      const entry: (ModelsStoreEntry & { baseUrl?: string }) | undefined = await store.read(id, options);
      return entry?.baseUrl === baseUrl(id) ? entry : undefined;
    },
    write: (id, entry, options) => {
      const kept: ModelsStoreEntry & { baseUrl?: string } = { ...entry, baseUrl: baseUrl(id) };
      return store.write(id, kept, options);
    },
    delete: (id, options) => store.delete(id, options),
  };
}

/**
 * The runtime's providers (plan 2g Task 8, spec "Boot, runtime and the conversation's provider"): one pi-ai `Models`
 * with every listed provider registered, and each keyed provider's placeholder.
 *
 * A key reaches pi-ai as the provider's **stored credential**, never through an env name: pi-ai reads the credential
 * store by provider id before any ambient source ("A stored credential owns the provider: ambient/env is consulted
 * only when nothing is stored", pi-ai 1.8.0 `dist/auth/resolve.js` L4–36, through `Models.getAuth`, `dist/models.js`
 * L348–354, which every request calls, L437), and `envApiKeyAuth` and the built-in resolvers return
 * `credential.key` first (`dist/auth/helpers.js` L16–19, `dist/providers/anthropic.js` L17–19). So two providers that
 * ask the same env name (pi-ai's `moonshotai` and `moonshotai-cn` both ask `MOONSHOT_API_KEY`) each get their own
 * placeholder, and a provider without a stored key resolves none. The ambient env answers nothing ([`ProviderSet.env`]).
 */
export class ProviderSet {
  readonly models: MutableModels;
  /** The credential store pi-ai reads (read-only to pi-ai; Rust owns the secrets). */
  readonly credentials: CredentialStore;
  /** Provider id → the placeholder of its stored key. */
  #placeholders = new Map<string, string>();
  /** Provider id → how its placeholder is stored: `oauth` is a signed-in token pi-ai never refreshes (`oauth-stubs.ts`). */
  #kinds = new Map<string, "api_key" | "oauth">();
  /** Registered custom provider id → its definition as last applied (JSON), to skip unchanged ones. */
  #customs = new Map<string, string>();
  /** Extension name → the `Provider`s its entry modules export (installed extensions and built-ins). */
  #offered = new Map<string, Map<string, Provider>>();
  /** The extension provider entries of the list last applied: provider id → its extension. */
  #listed = new Map<string, string>();
  /** The extension providers registered in `models`: id → the offered object and the wrapper registered for it. */
  #registered = new Map<string, { source: Provider; wrapper: Provider }>();
  /** Extension provider id → its model refresh in flight (`Models.refresh`), and the controller that cancels it. */
  #refreshing = new Map<string, { done: Promise<void>; controller: AbortController }>();

  readonly #retryDelaysMs: readonly number[];
  readonly #refreshTimeoutMs: number;

  /** `modelsStore` keeps the fetched model lists (pi-ai's default is in memory); the times are for tests. */
  constructor({
    modelsStore,
    retryDelaysMs = RETRY_DELAYS_MS,
    refreshTimeoutMs = REFRESH_TIMEOUT_MS,
  }: { modelsStore?: ModelsStore; retryDelaysMs?: readonly number[]; refreshTimeoutMs?: number } = {}) {
    this.#retryDelaysMs = retryDelaysMs;
    this.#refreshTimeoutMs = refreshTimeoutMs;
    const placeholders = this.#placeholders;
    const kinds = this.#kinds;
    // An `oauth` credential is the placeholder as the access token, valid forever: pi-ai refreshes only when
    // `Date.now() + 5 min >= expires` (`dist/auth/resolve.js` L96–105), so no JS refresh ever runs; Rust refreshes
    // and egress substitutes the real token.
    const read = (id: string): Credential | undefined => {
      const key = placeholders.get(id);
      if (key === undefined) return undefined;
      return kinds.get(id) === "oauth"
        ? ({ type: "oauth", access: key, refresh: "", expires: Number.MAX_SAFE_INTEGER } satisfies Credential)
        : ({ type: "api_key", key } satisfies Credential);
    };
    const credentials: CredentialStore = {
      read: async id => read(id),
      list: async () => [...placeholders.keys()].map(providerId => ({ providerId, type: kinds.get(providerId) ?? ("api_key" as const) })),
      modify: async () => {
        throw new Error(READ_ONLY);
      },
      delete: async () => {
        throw new Error(READ_ONLY);
      },
    };
    this.credentials = credentials;
    const store = modelsStore && sameAddressStore(modelsStore, id => this.models.getProvider(id)?.baseUrl);
    this.models = createModels({ credentials, modelsStore: store, authContext: { env: n => this.env(n), fileExists: async () => false } });
  }

  /**
   * Makes the runtime's providers `list`: registers each listed built-in not registered yet (a key change does not
   * re-register one), upserts each listed custom provider whose definition changed (`Models.setProvider`, pi-ai 1.8.0
   * `dist/models.d.ts` L208–213), deletes each custom provider no longer listed (`deleteProvider`), and replaces the
   * stored keys with the listed placeholders. An `extension` entry whose id lacks the `ext-` prefix or that names no
   * extension is skipped silently, so a stray entry cannot block the other changes. The whole list is checked first: a bad entry (`invalid: …`) changes
   * nothing.
   */
  apply(list: BootProvider[]): void {
    if (!Array.isArray(list)) throw new Error("invalid: providers must be a list");
    const customs = new Map<string, { def: CustomProviderDef; json: string }>();
    const builtins: string[] = [];
    const listed = new Map<string, string>();
    const placeholders = new Map<string, string>();
    const kinds = new Map<string, "api_key" | "oauth">();
    for (const p of list) {
      if (typeof p?.id !== "string") throw new Error("invalid: a provider needs an id");
      if (p.placeholder !== undefined && p.placeholder !== `pidroid-secret:provider-${p.id}`) {
        throw new Error(`invalid: bad placeholder for ${p.id}`);
      }
      if (p.credential !== undefined && p.credential !== "api_key" && p.credential !== "oauth") {
        throw new Error(`invalid: bad credential for ${p.id}`);
      }
      if (p.kind === "builtin") {
        if (!Object.hasOwn(BUILTIN_FACTORIES, p.id)) throw new Error(`invalid: no built-in provider ${p.id}`);
        builtins.push(p.id);
      } else if (p.kind === "custom") {
        if (!p.id.startsWith("custom-") || typeof p.name !== "string" || typeof p.baseUrl !== "string" || !Array.isArray(p.models)) {
          throw new Error(`invalid: bad custom provider ${p.id}`);
        }
        const def: CustomProviderDef = {
          id: p.id,
          name: p.name,
          baseUrl: p.baseUrl,
          models: p.models,
          ...(p.env === undefined ? {} : { env: p.env }),
        };
        customs.set(p.id, { def, json: JSON.stringify(def) });
      } else if (p.kind === "extension") {
        // Its `Provider` object comes from the extension's own entry (`offerExtension`); here only the entry that
        // lets it register, and its placeholder, are kept. An entry that is not `ext-` prefixed or names no extension
        // is ignored whole: nothing registers for it and no key reaches it.
        if (!p.id.startsWith(EXT_PROVIDER_PREFIX) || typeof p.ext !== "string" || p.ext === "") continue;
        listed.set(p.id, p.ext);
      } else {
        throw new Error(`invalid: bad provider kind for ${p.id}`);
      }
      if (p.placeholder !== undefined) {
        placeholders.set(p.id, p.placeholder);
        kinds.set(p.id, p.credential ?? "api_key");
      }
    }
    const refresh = new Set<string>();
    for (const id of builtins) {
      if (this.models.getProvider(id) !== undefined) continue;
      this.models.setProvider(BUILTIN_FACTORIES[id]!());
      refresh.add(id);
    }
    for (const id of [...this.#customs.keys()]) {
      if (!customs.has(id)) {
        this.models.deleteProvider(id);
        this.#customs.delete(id);
        this.#stopRefresh(id);
      }
    }
    for (const [id, { def, json }] of customs) {
      if (this.#customs.get(id) === json) continue;
      this.models.setProvider(customProvider(def));
      this.#customs.set(id, json);
      refresh.add(id);
    }
    const before = new Map(this.#placeholders);
    this.#listed = listed;
    const registered = this.#syncExtensions();
    this.#placeholders.clear();
    this.#kinds.clear();
    for (const [id, placeholder] of placeholders) this.#placeholders.set(id, placeholder);
    for (const [id, kind] of kinds) this.#kinds.set(id, kind);
    // A refresh reads the stored key, so it starts after the new keys are in: for each provider just registered, of any
    // kind, and each one whose key was set, replaced or removed. An unchanged `apply` starts none.
    for (const id of registered) refresh.add(id);
    for (const id of new Set([...before.keys(), ...placeholders.keys()])) {
      if (before.get(id) !== placeholders.get(id)) refresh.add(id);
    }
    this.#refreshModels(refresh);
  }

  /**
   * Replaces extension `ext`'s offered providers (the `Provider`s its entries export, checked against its manifest by
   * the caller). They register only while Rust's list has an `extension` entry with the same id and `ext`.
   */
  offerExtension(ext: string, providers: Provider[]): void {
    // Keyed by the id each has now: a provider whose `id` later changes is still the one listed under this id.
    this.#offered.set(ext, new Map(providers.map(p => [p.id, p])));
    this.#refreshModels(this.#syncExtensions());
  }

  /** Drops everything extension `ext` offered, and deletes its registered providers. */
  withdrawExtension(ext: string): void {
    this.#offered.delete(ext);
    this.#syncExtensions();
  }

  /**
   * Makes the registered extension providers exactly those offered by an extension that Rust's list names: deletes
   * each registered one no longer wanted or replaced by another object, then registers (`Models.setProvider`) each
   * wanted one not registered. Returns the ids it registered.
   */
  #syncExtensions(): string[] {
    const wanted = new Map<string, Provider>();
    for (const [id, ext] of this.#listed) {
      const provider = this.#offered.get(ext)?.get(id);
      if (provider === undefined) continue;
      // Never over another kind's provider of the same id.
      if (this.models.getProvider(id) !== undefined && !this.#registered.has(id)) continue;
      wanted.set(id, provider);
    }
    for (const [id, registered] of [...this.#registered]) {
      if (wanted.get(id) === registered.source) continue;
      this.models.deleteProvider(id);
      this.#registered.delete(id);
      this.#stopRefresh(id);
    }
    const added: string[] = [];
    for (const [id, provider] of wanted) {
      if (this.#registered.has(id)) continue;
      const wrapper = pinnedProvider(id, provider);
      this.models.setProvider(wrapper);
      this.#registered.set(id, { source: provider, wrapper });
      added.push(id);
    }
    return added;
  }

  /**
   * Starts `Models.refresh` for each registered provider in `ids` that has a dynamic list (`refreshModels`; pi-ai 1.8.0
   * README "Custom Providers": `refresh` restores the stored list, then fetches a new one, and runs a provider only once
   * it is configured). It is not awaited; a failure, or a try longer than
   * `REFRESH_TIMEOUT_MS`, is logged and tried again a few times (`RETRY_DELAYS_MS`), and the
   * provider keeps the list it had. A refresh already running for a provider is superseded.
   */
  #refreshModels(ids: Iterable<string>): void {
    for (const id of ids) {
      if (this.models.getProvider(id)?.refreshModels === undefined) continue;
      const controller = new AbortController();
      const done = this.#refreshUntilFetched(id, controller.signal).finally(() => {
        if (this.#refreshing.get(id)?.controller === controller) this.#refreshing.delete(id);
      });
      this.#refreshing.get(id)?.controller.abort();
      this.#refreshing.set(id, { done, controller });
    }
  }

  async #refreshUntilFetched(id: string, signal: AbortSignal): Promise<void> {
    for (const delay of [...this.#retryDelaysMs, undefined]) {
      let error: unknown;
      const timeout = new AbortController();
      const timer = setTimeout(() => timeout.abort(), this.#refreshTimeoutMs);
      try {
        const result = await this.models.refresh({ providers: [id], signal: AbortSignal.any([signal, timeout.signal]) });
        error = result.errors.get(id) ?? (result.aborted ? new Error("timed out") : undefined);
      } catch (e) {
        error = e;
      } finally {
        clearTimeout(timer);
      }
      if (error === undefined || signal.aborted) return;
      console.error(`pidroid: refreshing the models of ${id} failed: ${error instanceof Error ? error.message : String(error)}`);
      if (delay === undefined) return;
      await pause(delay, signal);
      if (signal.aborted) return;
    }
  }

  /** The registered providers that have a dynamic model list (the ones {@link refreshNow} accepts). */
  refreshable(): string[] {
    return this.models.getProviders().filter(p => p.refreshModels !== undefined).map(p => p.id);
  }

  /**
   * Refreshes provider `id`'s model list now and resolves when it has finished (the user asked for it, as opposed to the
   * refresh a key change starts). A refresh already running for it is superseded. Rejects with the provider's own error
   * when the refresh failed (its previous list stays), and with `invalid: …` when the provider is not registered or has
   * no dynamic list. A provider with no key stored is not refreshed (pi-ai runs a refresh only once the provider is
   * configured) and nothing fails: callers check for the key first.
   */
  async refreshNow(id: string): Promise<void> {
    if (this.models.getProvider(id)?.refreshModels === undefined) throw new Error(`invalid: ${id} has no model list to refresh`);
    const controller = new AbortController();
    const run = this.models.refresh({ providers: [id], signal: controller.signal });
    const done = run
      .then(
        () => undefined,
        () => undefined,
      )
      .finally(() => {
        if (this.#refreshing.get(id)?.controller === controller) this.#refreshing.delete(id);
      });
    this.#refreshing.get(id)?.controller.abort();
    this.#refreshing.set(id, { done, controller });
    const result = await run;
    // A newer refresh aborted this one and now owns the list: wait for it rather than report the abort.
    if (controller.signal.aborted) {
      await this.#refreshing.get(id)?.done;
      return;
    }
    for (const [, error] of result.errors) throw error instanceof Error ? error : new Error(String(error));
  }

  /** Aborts the model refresh of provider `id` that is running, for a provider that was just deleted. */
  #stopRefresh(id: string): void {
    this.#refreshing.get(id)?.controller.abort();
    this.#refreshing.delete(id);
  }

  /**
   * Resolves when the model refresh of provider `id` that is running now has finished, or after `timeoutMs`, whichever
   * is first; at once when none is running. It never rejects: callers check the model list afterwards.
   */
  async refreshSettled(id: string, timeoutMs: number): Promise<void> {
    const running = this.#refreshing.get(id);
    if (running === undefined) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<void>(resolve => {
      timer = setTimeout(resolve, timeoutMs);
    });
    try {
      await Promise.race([running.done, timeout]);
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Whether pi-ai lists model `modelId` of provider `id`, waiting up to `timeoutMs` (or until `signal` aborts) while the
   * provider's model refresh runs; one is started when the model is missing and none is running. It answers as soon as
   * the model is listed or the refresh has ended, and at once for a provider with a fixed list. It never rejects.
   */
  async waitForModel(id: string, modelId: string, timeoutMs: number, signal?: AbortSignal): Promise<boolean> {
    const listed = (): boolean => this.models.getModel(id, modelId) !== undefined;
    const deadline = Date.now() + timeoutMs;
    if (!listed() && !this.#refreshing.has(id)) this.#refreshModels([id]);
    while (!listed() && this.#refreshing.has(id) && Date.now() < deadline && signal?.aborted !== true) {
      await this.refreshSettled(id, LISTED_POLL_MS);
    }
    return listed();
  }

  /** Aborts every model refresh that is running, for a runtime that closes. */
  close(): void {
    for (const id of [...this.#refreshing.keys()]) this.#stopRefresh(id);
  }

  /** The ambient env pi-ai's resolvers ask: nothing. Keys are stored credentials (see the class doc). */
  async env(_name: string): Promise<string | undefined> {
    return undefined;
  }

  /** Provider `id`'s placeholder while its key is stored. */
  placeholder(id: string): string | undefined {
    return this.#placeholders.get(id);
  }

  /** Extension provider `id`'s placeholder while its key is stored, for extension `ext` only when `ext` declares `id`. */
  extensionPlaceholder(ext: string, id: string): string | undefined {
    return this.#listed.get(id) === ext ? this.#placeholders.get(id) : undefined;
  }
}

/** A conversation's provider, model and thinking level (pi-durable `AgentState.model` and `thinkingLevel`). */
export type AgentChoice = { provider: string; modelId: string; thinkingLevel: string };
/**
 * A chat model as the picker lists it (pi-ai `Model`), with its provider, levels (`getSupportedThinkingLevels`) and
 * whether it takes images (`input` holds `"image"`; pi-ai replaces the images sent to any other model with a note).
 */
export type ModelInfo = {
  provider: string;
  id: string;
  name: string;
  contextWindow: number;
  thinkingLevels: string[];
  images: boolean;
};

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
      images: m.input.includes("image"),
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
