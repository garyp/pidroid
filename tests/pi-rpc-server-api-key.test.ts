/**
 * Unit tests for list_models and for the Pi RPC server's error-wrapping
 * behavior (no double "Error: " prefix on the wire), using synchronous and
 * async command handlers as exercised through the provider-key commands.
 *
 * Provider-key-specific coverage (set/remove/list/get) lives in
 * tests/pi-rpc-server-auth.test.ts, which routes through the post-migration
 * CredentialStore + ModelRuntime APIs. This file keeps the list_models
 * coverage (unaffected by that migration) and the error-wrapping regression
 * tests, updated to use the same CredentialStore/ModelRuntime fakes.
 *
 * Mocks: credentialStore, modelRuntime, modelRegistry — no real Stronghold or
 * OPFS required.
 */
import { describe, expect, it, vi } from "vitest";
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

type Credential = { type: "api_key"; key?: string } | { type: "oauth"; [k: string]: unknown };

/** In-memory stand-in for pi-ai's CredentialStore, matching its async contract. */
function makeFakeCredentialStore(initial: Record<string, Credential> = {}) {
  const store = new Map<string, Credential>(Object.entries(initial));
  return {
    read: vi.fn(async (providerId: string) => store.get(providerId)),
    list: vi.fn(async () =>
      Array.from(store.entries()).map(([providerId, cred]) => ({ providerId, type: cred.type })),
    ),
    modify: vi.fn(async (providerId: string, fn: (current: Credential | undefined) => Promise<Credential | undefined>) => {
      const next = await fn(store.get(providerId));
      if (next === undefined) {
        store.delete(providerId);
      } else {
        store.set(providerId, next);
      }
      return next;
    }),
    delete: vi.fn(async (providerId: string) => {
      store.delete(providerId);
    }),
    _store: store,
  };
}

function makeFakeModelRuntime(configuredProviders: string[] = []) {
  const configured = new Set(configuredProviders);
  return {
    reloadConfig: vi.fn().mockResolvedValue(undefined),
    hasConfiguredAuth: vi.fn((provider: string) => configured.has(provider)),
    getModel: vi.fn().mockReturnValue(undefined),
    getAvailable: vi.fn().mockResolvedValue([]),
  };
}

function makeFakeModelRegistry(models: Array<{ id: string; provider: string; name: string }> = []) {
  return {
    getAll: vi.fn(() =>
      models.map((m) => ({
        id: m.id,
        provider: m.provider,
        name: m.name,
        // Include extra fields a real Model would have. `reasoning` is read
        // too, via getSupportedThinkingLevels -> ModelInfo.thinkingLevels.
        api: "anthropic-messages",
        reasoning: false,
        input: ["text"],
      })),
    ),
    getAvailable: vi.fn().mockReturnValue([]),
  };
}

function makeFakeSession() {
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
    modelRuntime: { getModel: vi.fn().mockReturnValue(undefined) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue("claude-opus"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("medium"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(false),
    },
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

// ---------------------------------------------------------------------------
// Tests: list_models
// ---------------------------------------------------------------------------

describe("list_models", () => {
  it("returns empty array when registry has no models", async () => {
    const modelRegistry = makeFakeModelRegistry([]);
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.sendListModels();
    expect(models).toEqual([]);
  });

  it("returns all models from the registry with id, provider, displayName fields", async () => {
    const modelRegistry = makeFakeModelRegistry([
      { id: "claude-opus-4-5", provider: "anthropic", name: "Claude Opus 4.5" },
      { id: "gpt-4o", provider: "openai", name: "GPT-4o" },
      { id: "gemini-2.0-flash", provider: "google", name: "Gemini 2.0 Flash" },
    ]);
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.sendListModels();
    expect(models).toHaveLength(3);
    // thinkingLevels is ["off"] because these fixtures are reasoning: false —
    // pi-ai's getSupportedThinkingLevels short-circuits for a non-reasoning
    // model, which is exactly what the Settings picker must not override.
    expect(models[0]).toEqual({
      id: "claude-opus-4-5", provider: "anthropic", displayName: "Claude Opus 4.5", thinkingLevels: ["off"],
    });
    expect(models[1]).toEqual({ id: "gpt-4o", provider: "openai", displayName: "GPT-4o", thinkingLevels: ["off"] });
    expect(models[2]).toEqual({
      id: "gemini-2.0-flash", provider: "google", displayName: "Gemini 2.0 Flash", thinkingLevels: ["off"],
    });
  });

  it("returns models without displayName field when model has no name", async () => {
    // Registry with a model that has empty name
    const modelRegistry = {
      getAll: vi.fn(() => [{ id: "some-model", provider: "custom", name: "", api: "openai-chat", reasoning: false, input: ["text"] }]),
      getAvailable: vi.fn().mockReturnValue([]),
    };
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.sendListModels();
    expect(models).toHaveLength(1);
    expect(models[0]).toEqual({ id: "some-model", provider: "custom", thinkingLevels: ["off"] });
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
// Tests: Error wrapping — server layer 1 fix
// ---------------------------------------------------------------------------

describe("Error wrapping — no double-prefix on wire", () => {
  it("rejects with message 'No API key' (not 'Error: No API key') when server throws", async () => {
    const store = makeFakeCredentialStore();
    // Make modify() throw a plain Error
    store.modify.mockImplementation(() => {
      throw new Error("No API key");
    });
    const runtime = makeFakeModelRuntime();
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
    });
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
    const store = makeFakeCredentialStore({ anthropic: { type: "api_key", key: "sk-ant-existing" } });
    store.delete.mockImplementation(() => {
      throw new Error("Stronghold write rejected");
    });
    const runtime = makeFakeModelRuntime();
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
    });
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
    const store = makeFakeCredentialStore();
    store.modify.mockImplementation(() => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw "plain string error";
    });
    const runtime = makeFakeModelRuntime();
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
    });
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
