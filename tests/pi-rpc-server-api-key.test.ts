/**
 * Unit tests for the new Pi RPC commands that route LLM provider API keys
 * through pi-coding-agent's AuthStorage (the slot ModelRegistry actually reads),
 * and for the list_models command.
 *
 * Commands tested:
 *   - list_models         → modelRegistry.getAll() mapped to ModelInfo wire shape
 *   - set_provider_api_key → authStorage.set(provider, { type: "api_key", key })
 *   - remove_provider_api_key → authStorage.remove(provider)
 *   - list_provider_api_keys → authStorage.hasAuth(provider) for each registered provider
 *   - get_provider_api_key → authStorage.getApiKey(provider)
 *
 * Mocks: authStorage, modelRegistry — no real Stronghold or OPFS required.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

// ---------------------------------------------------------------------------
// Module mocks — only node-fs and tauri/core; no real I/O needed
// ---------------------------------------------------------------------------

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array(0)),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

// ---------------------------------------------------------------------------
// Fake builders
// ---------------------------------------------------------------------------

function makeFakeAuthStorage(initialData: Record<string, string> = {}) {
  // In-memory key store: provider → api key string
  const store: Record<string, string> = { ...initialData };
  return {
    set: vi.fn((provider: string, credential: { type: string; key: string }) => {
      store[provider] = credential.key;
    }),
    remove: vi.fn((provider: string) => {
      delete store[provider];
    }),
    has: vi.fn((provider: string) => provider in store),
    hasAuth: vi.fn((provider: string) => provider in store),
    getApiKey: vi.fn(async (provider: string) => store[provider] ?? undefined),
    list: vi.fn(() => Object.keys(store)),
    // expose for test assertions
    _store: store,
  };
}

type FakeAuthStorage = ReturnType<typeof makeFakeAuthStorage>;

function makeFakeModelRegistry(models: Array<{ id: string; provider: string; name: string }> = []) {
  return {
    getAll: vi.fn(() =>
      models.map((m) => ({
        id: m.id,
        provider: m.provider,
        name: m.name,
        // Include extra fields a real Model would have; the handler only uses id/provider/name
        api: "anthropic-messages",
        reasoning: false,
        input: ["text"],
      })),
    ),
    hasAuth: vi.fn((provider: string) => models.some((m) => m.provider === provider)),
  };
}

function makeFakeSession(authStorage?: FakeAuthStorage, modelRegistry?: ReturnType<typeof makeFakeModelRegistry>) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-apikey-test",
    messages: [],
    sessionManager: {
      getLeafId: vi.fn().mockReturnValue("leaf-1"),
      getSessionDir: vi.fn().mockReturnValue("/sessions"),
    },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn().mockResolvedValue(undefined),
    abort: vi.fn().mockResolvedValue(undefined),
    setModel: vi.fn().mockResolvedValue(undefined),
    setSessionName: vi.fn(),
    compact: vi.fn().mockResolvedValue({ summary: "compacted" }),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn().mockResolvedValue(undefined),
    followUp: vi.fn().mockResolvedValue(undefined),
    clearQueue: vi.fn(),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({}),
    exportToJsonl: vi.fn(),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    modelRegistry: modelRegistry ?? { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue("claude-opus"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("medium"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(false),
    },
    _authStorage: authStorage,
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

/** Flush microtask queue (in-memory channel delivers via queueMicrotask). */
const flush = () => new Promise<void>((resolve) => queueMicrotask(resolve));

// ---------------------------------------------------------------------------
// Tests: list_models
// ---------------------------------------------------------------------------

describe("list_models", () => {
  it("returns empty array when registry has no models", async () => {
    const authStorage = makeFakeAuthStorage();
    const modelRegistry = makeFakeModelRegistry([]);
    const session = makeFakeSession(authStorage, modelRegistry);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.sendListModels();
    expect(models).toEqual([]);
  });

  it("returns all models from the registry with id, provider, displayName fields", async () => {
    const authStorage = makeFakeAuthStorage();
    const modelRegistry = makeFakeModelRegistry([
      { id: "claude-opus-4-5", provider: "anthropic", name: "Claude Opus 4.5" },
      { id: "gpt-4o", provider: "openai", name: "GPT-4o" },
      { id: "gemini-2.0-flash", provider: "google", name: "Gemini 2.0 Flash" },
    ]);
    const session = makeFakeSession(authStorage, modelRegistry);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.sendListModels();
    expect(models).toHaveLength(3);
    expect(models[0]).toEqual({ id: "claude-opus-4-5", provider: "anthropic", displayName: "Claude Opus 4.5" });
    expect(models[1]).toEqual({ id: "gpt-4o", provider: "openai", displayName: "GPT-4o" });
    expect(models[2]).toEqual({ id: "gemini-2.0-flash", provider: "google", displayName: "Gemini 2.0 Flash" });
  });

  it("returns models without displayName field when model has no name", async () => {
    const authStorage = makeFakeAuthStorage();
    // Registry with a model that has empty name
    const modelRegistry = {
      getAll: vi.fn(() => [{ id: "some-model", provider: "custom", name: "", api: "openai-chat", reasoning: false, input: ["text"] }]),
      hasAuth: vi.fn().mockReturnValue(false),
    };
    const session = makeFakeSession(authStorage, modelRegistry);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.sendListModels();
    expect(models).toHaveLength(1);
    expect(models[0]).toEqual({ id: "some-model", provider: "custom" });
  });

  it("fails loudly when modelRegistry is not configured", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendListModels()).rejects.toThrow("modelRegistry not configured");
  });
});

// ---------------------------------------------------------------------------
// Tests: set_provider_api_key
// ---------------------------------------------------------------------------

describe("set_provider_api_key", () => {
  let authStorage: FakeAuthStorage;
  let client: PiRpcClient;

  beforeEach(() => {
    authStorage = makeFakeAuthStorage();
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    client = new PiRpcClient(port1 as any);
  });

  it("stores the key via authStorage.set with type api_key", async () => {
    await client.sendSetProviderApiKey("anthropic", "sk-ant-test-key");

    expect(authStorage.set).toHaveBeenCalledOnce();
    expect(authStorage.set).toHaveBeenCalledWith("anthropic", { type: "api_key", key: "sk-ant-test-key" });
  });

  it("resolves without error on success", async () => {
    await expect(client.sendSetProviderApiKey("openai", "sk-openai-test")).resolves.toBeUndefined();
  });

  it("rejects loudly when provider is empty string", async () => {
    await expect(client.sendSetProviderApiKey("", "some-key")).rejects.toThrow("provider must be a non-empty string");
  });

  it("rejects loudly when key is empty string", async () => {
    await expect(client.sendSetProviderApiKey("anthropic", "")).rejects.toThrow("key must be a non-empty string");
  });

  it("fails loudly when authStorage is not configured", async () => {
    const session2 = makeFakeSession();
    const runtime2 = makeFakeRuntime(session2);
    const { port1: p1, port2: p2 } = createInMemoryChannel();
    createPiRpcServer({ port: p2 as any, runtime: runtime2 });
    const client2 = new PiRpcClient(p1 as any);

    await expect(client2.sendSetProviderApiKey("anthropic", "key")).rejects.toThrow("authStorage not configured");
  });
});

// ---------------------------------------------------------------------------
// Tests: remove_provider_api_key
// ---------------------------------------------------------------------------

describe("remove_provider_api_key", () => {
  let authStorage: FakeAuthStorage;
  let client: PiRpcClient;

  beforeEach(() => {
    authStorage = makeFakeAuthStorage({ anthropic: "sk-ant-existing" });
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    client = new PiRpcClient(port1 as any);
  });

  it("calls authStorage.remove with the given provider", async () => {
    await client.sendRemoveProviderApiKey("anthropic");
    expect(authStorage.remove).toHaveBeenCalledOnce();
    expect(authStorage.remove).toHaveBeenCalledWith("anthropic");
  });

  it("resolves without error on success", async () => {
    await expect(client.sendRemoveProviderApiKey("anthropic")).resolves.toBeUndefined();
  });

  it("rejects loudly when provider is empty string", async () => {
    await expect(client.sendRemoveProviderApiKey("")).rejects.toThrow("provider must be a non-empty string");
  });

  it("fails loudly when authStorage is not configured", async () => {
    const session2 = makeFakeSession();
    const runtime2 = makeFakeRuntime(session2);
    const { port1: p1, port2: p2 } = createInMemoryChannel();
    createPiRpcServer({ port: p2 as any, runtime: runtime2 });
    const client2 = new PiRpcClient(p1 as any);

    await expect(client2.sendRemoveProviderApiKey("anthropic")).rejects.toThrow("authStorage not configured");
  });
});

// ---------------------------------------------------------------------------
// Tests: list_provider_api_keys
// ---------------------------------------------------------------------------

describe("list_provider_api_keys", () => {
  it("returns empty array when no keys are configured", async () => {
    const authStorage = makeFakeAuthStorage();
    const modelRegistry = makeFakeModelRegistry([
      { id: "claude-opus-4-5", provider: "anthropic", name: "Claude Opus 4.5" },
      { id: "gpt-4o", provider: "openai", name: "GPT-4o" },
    ]);
    const session = makeFakeSession(authStorage, modelRegistry);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const providers = await client.sendListProviderApiKeys();
    expect(providers).toEqual([]);
  });

  it("returns providers that have keys, de-duplicating across models", async () => {
    const authStorage = makeFakeAuthStorage({ anthropic: "sk-ant-key", openai: "sk-openai-key" });
    const modelRegistry = makeFakeModelRegistry([
      { id: "claude-opus-4-5", provider: "anthropic", name: "Claude Opus 4.5" },
      { id: "claude-sonnet-4-5", provider: "anthropic", name: "Claude Sonnet 4.5" },
      { id: "gpt-4o", provider: "openai", name: "GPT-4o" },
      { id: "gemini-2.0-flash", provider: "google", name: "Gemini 2.0 Flash" },
    ]);
    const session = makeFakeSession(authStorage, modelRegistry);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const providers = await client.sendListProviderApiKeys();
    // anthropic + openai should be returned (google has no key)
    expect(providers).toHaveLength(2);
    expect(providers).toContain("anthropic");
    expect(providers).toContain("openai");
    expect(providers).not.toContain("google");
  });

  it("fails loudly when neither authStorage nor modelRegistry is configured", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendListProviderApiKeys()).rejects.toThrow("authStorage not configured");
  });
});

// ---------------------------------------------------------------------------
// Tests: get_provider_api_key
// ---------------------------------------------------------------------------

describe("get_provider_api_key", () => {
  it("returns the stored key for a configured provider", async () => {
    const authStorage = makeFakeAuthStorage({ anthropic: "sk-ant-my-key" });
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    const client = new PiRpcClient(port1 as any);

    const key = await client.sendGetProviderApiKey("anthropic");
    expect(key).toBe("sk-ant-my-key");
  });

  it("returns null for a provider with no key", async () => {
    const authStorage = makeFakeAuthStorage();
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    const client = new PiRpcClient(port1 as any);

    const key = await client.sendGetProviderApiKey("openai");
    expect(key).toBeNull();
  });

  it("reflects set/remove round-trip correctly", async () => {
    const authStorage = makeFakeAuthStorage();
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    const client = new PiRpcClient(port1 as any);

    // No key initially
    expect(await client.sendGetProviderApiKey("mistral")).toBeNull();

    // Set the key
    await client.sendSetProviderApiKey("mistral", "sk-mistral-key");
    expect(await client.sendGetProviderApiKey("mistral")).toBe("sk-mistral-key");

    // Remove it
    await client.sendRemoveProviderApiKey("mistral");
    expect(await client.sendGetProviderApiKey("mistral")).toBeNull();
  });

  it("fails loudly when authStorage is not configured", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendGetProviderApiKey("anthropic")).rejects.toThrow("authStorage not configured");
  });
});

// ---------------------------------------------------------------------------
// Tests: Error wrapping — server layer 1 fix
// ---------------------------------------------------------------------------

describe("Error wrapping — no double-prefix on wire", () => {
  it("rejects with message 'No API key' (not 'Error: No API key') when server throws", async () => {
    const authStorage = makeFakeAuthStorage();
    // Make set() throw a plain Error
    authStorage.set.mockImplementation(() => {
      throw new Error("No API key");
    });
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    const client = new PiRpcClient(port1 as any);

    let caughtMessage = "";
    try {
      await client.sendSetProviderApiKey("anthropic", "key");
    } catch (err) {
      caughtMessage = (err as Error).message;
    }
    // The message must not start with "Error: " — the server must strip the prefix
    expect(caughtMessage).toBe("No API key");
    expect(caughtMessage).not.toMatch(/^Error:/);
  });

  it("rejects with a bare message when the server throws a generic error", async () => {
    const authStorage = makeFakeAuthStorage();
    authStorage.remove.mockImplementation(() => {
      throw new Error("Stronghold write rejected");
    });
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    const client = new PiRpcClient(port1 as any);

    let caughtMessage = "";
    try {
      await client.sendRemoveProviderApiKey("anthropic");
    } catch (err) {
      caughtMessage = (err as Error).message;
    }
    expect(caughtMessage).toBe("Stronghold write rejected");
    expect(caughtMessage).not.toMatch(/^Error:/);
  });

  it("rejects with the string directly when the server throws a non-Error value", async () => {
    const authStorage = makeFakeAuthStorage();
    authStorage.set.mockImplementation(() => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw "plain string error";
    });
    const session = makeFakeSession(authStorage);
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, authStorage: authStorage as any });
    const client = new PiRpcClient(port1 as any);

    let caughtMessage = "";
    try {
      await client.sendSetProviderApiKey("anthropic", "key");
    } catch (err) {
      caughtMessage = (err as Error).message;
    }
    expect(caughtMessage).toBe("plain string error");
  });

  it("handler that throws synchronously does not double-prefix the error message", async () => {
    // set_model throws synchronously — it IS awaited before ack, so the error
    // surfaces as a rejected RPC response (unlike prompt, which acks first).
    const session = makeFakeSession();
    session.setModel = vi.fn().mockRejectedValue(new Error("model not found"));
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    let caughtMessage = "";
    try {
      await client.send({ type: "set_model", model: { id: "bad-model", provider: "openai" } } as any);
    } catch (err) {
      caughtMessage = (err as Error).message;
    }
    expect(caughtMessage).toBe("model not found");
    expect(caughtMessage).not.toMatch(/^Error:/);
  });
});

// Suppress unused import warning — flush is declared but only used to ensure
// async delivery in tests that need it. Asserting it's a function suffices.
void flush;
