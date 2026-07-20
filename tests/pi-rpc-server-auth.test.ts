/**
 * Unit tests for the Pi RPC provider-key commands after the Pi 0.80.10
 * migration: they now route through pi-ai's `CredentialStore` (write/read/
 * enumerate) and pi-coding-agent's `ModelRuntime` (reload + auth-check),
 * instead of the removed `AuthStorage`.
 *
 * Commands tested:
 *   - set_provider_api_key    → credentialStore.modify(provider, () => ({ type: "api_key", key })) + modelRuntime.reloadConfig()
 *   - remove_provider_api_key → credentialStore.delete(provider) + modelRuntime.reloadConfig()
 *   - get_provider_api_key    → credentialStore.read(provider)
 *   - list_provider_api_keys  → modelRuntime.hasConfiguredAuth(provider) for each registered provider
 *
 * Mocks: credentialStore, modelRuntime, modelRegistry — no real Stronghold or
 * OPFS required.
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

type Credential = { type: "api_key"; key?: string } | { type: "oauth"; [k: string]: unknown };

/** In-memory stand-in for pi-ai's CredentialStore, matching its async contract. */
function makeFakeCredentialStore(initial: Record<string, Credential> = {}) {
  const store = new Map<string, Credential>(Object.entries(initial));
  const impl = {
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
    // expose for test assertions
    _store: store,
  };
  return impl;
}

type FakeCredentialStore = ReturnType<typeof makeFakeCredentialStore>;

/** In-memory stand-in for pi-coding-agent's ModelRuntime, exposing only the
 * surface pi-rpc-server.ts touches for provider-key ops and set_model. */
function makeFakeModelRuntime(configuredProviders: string[] = []) {
  const configured = new Set(configuredProviders);
  return {
    reloadConfig: vi.fn().mockResolvedValue(undefined),
    hasConfiguredAuth: vi.fn((provider: string) => configured.has(provider)),
    getModel: vi.fn().mockReturnValue(undefined),
    getAvailable: vi.fn().mockResolvedValue([]),
    _configured: configured,
  };
}

type FakeModelRuntime = ReturnType<typeof makeFakeModelRuntime>;

function makeFakeModelRegistry(models: Array<{ id: string; provider: string; name: string }> = []) {
  return {
    getAll: vi.fn(() =>
      models.map((m) => ({
        id: m.id,
        provider: m.provider,
        name: m.name,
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
    sessionId: "sess-auth-test",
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
// Tests: set_provider_api_key
// ---------------------------------------------------------------------------

describe("set_provider_api_key", () => {
  let store: FakeCredentialStore;
  let runtime: FakeModelRuntime;
  let client: PiRpcClient;

  beforeEach(() => {
    store = makeFakeCredentialStore();
    runtime = makeFakeModelRuntime();
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
    });
    client = new PiRpcClient(port1 as any);
  });

  it("persists the key via credentialStore.modify and reloads the runtime", async () => {
    await client.sendSetProviderApiKey("anthropic", "sk-x");

    expect(await store.read("anthropic")).toEqual({ type: "api_key", key: "sk-x" });
    expect(runtime.reloadConfig).toHaveBeenCalled();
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

  it("fails loudly when credentialStore/modelRuntime are not configured", async () => {
    const session2 = makeFakeSession();
    const runtime2 = makeFakeRuntime(session2);
    const { port1: p1, port2: p2 } = createInMemoryChannel();
    createPiRpcServer({ port: p2 as any, runtime: runtime2 });
    const client2 = new PiRpcClient(p1 as any);

    await expect(client2.sendSetProviderApiKey("anthropic", "key")).rejects.toThrow(
      "credentialStore/modelRuntime not configured",
    );
  });
});

// ---------------------------------------------------------------------------
// Tests: remove_provider_api_key
// ---------------------------------------------------------------------------

describe("remove_provider_api_key", () => {
  let store: FakeCredentialStore;
  let runtime: FakeModelRuntime;
  let client: PiRpcClient;

  beforeEach(async () => {
    store = makeFakeCredentialStore();
    await store.modify("anthropic", async () => ({ type: "api_key", key: "sk-x" }));
    runtime = makeFakeModelRuntime();
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
    });
    client = new PiRpcClient(port1 as any);
  });

  it("deletes the credential via credentialStore.delete and reloads the runtime", async () => {
    await client.sendRemoveProviderApiKey("anthropic");

    expect(await store.read("anthropic")).toBeUndefined();
    expect(runtime.reloadConfig).toHaveBeenCalled();
  });

  it("resolves without error on success", async () => {
    await expect(client.sendRemoveProviderApiKey("anthropic")).resolves.toBeUndefined();
  });

  it("rejects loudly when provider is empty string", async () => {
    await expect(client.sendRemoveProviderApiKey("")).rejects.toThrow("provider must be a non-empty string");
  });

  it("fails loudly when credentialStore/modelRuntime are not configured", async () => {
    const session2 = makeFakeSession();
    const runtime2 = makeFakeRuntime(session2);
    const { port1: p1, port2: p2 } = createInMemoryChannel();
    createPiRpcServer({ port: p2 as any, runtime: runtime2 });
    const client2 = new PiRpcClient(p1 as any);

    await expect(client2.sendRemoveProviderApiKey("anthropic")).rejects.toThrow(
      "credentialStore/modelRuntime not configured",
    );
  });
});

// ---------------------------------------------------------------------------
// Tests: get_provider_api_key
// ---------------------------------------------------------------------------

describe("get_provider_api_key", () => {
  it("returns the stored key for a configured provider", async () => {
    const store = makeFakeCredentialStore();
    await store.modify("anthropic", async () => ({ type: "api_key", key: "sk-x" }));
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

    const key = await client.sendGetProviderApiKey("anthropic");
    expect(key).toBe("sk-x");
  });

  it("returns null for a provider with no key", async () => {
    const store = makeFakeCredentialStore();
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

    const key = await client.sendGetProviderApiKey("openai");
    expect(key).toBeNull();
  });

  it("fails loudly when credentialStore is not configured", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendGetProviderApiKey("anthropic")).rejects.toThrow("credentialStore not configured");
  });
});

// ---------------------------------------------------------------------------
// Tests: list_provider_api_keys
// ---------------------------------------------------------------------------

describe("list_provider_api_keys", () => {
  it("returns providers with configured auth, de-duplicating across models", async () => {
    const store = makeFakeCredentialStore();
    await store.modify("anthropic", async () => ({ type: "api_key", key: "sk-x" }));
    const runtime = makeFakeModelRuntime(["anthropic"]);
    const modelRegistry = makeFakeModelRegistry([
      { id: "claude-opus-4-5", provider: "anthropic", name: "Claude Opus 4.5" },
      { id: "claude-sonnet-4-5", provider: "anthropic", name: "Claude Sonnet 4.5" },
      { id: "gpt-4o", provider: "openai", name: "GPT-4o" },
    ]);
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
      modelRegistry: modelRegistry as any,
    });
    const client = new PiRpcClient(port1 as any);

    const providers = await client.sendListProviderApiKeys();
    expect(providers).toContain("anthropic");
    expect(providers).not.toContain("openai");
  });

  it("returns empty array when no providers have configured auth", async () => {
    const store = makeFakeCredentialStore();
    const runtime = makeFakeModelRuntime([]);
    const modelRegistry = makeFakeModelRegistry([
      { id: "claude-opus-4-5", provider: "anthropic", name: "Claude Opus 4.5" },
    ]);
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
      modelRuntime: runtime as any,
      modelRegistry: modelRegistry as any,
    });
    const client = new PiRpcClient(port1 as any);

    const providers = await client.sendListProviderApiKeys();
    expect(providers).toEqual([]);
  });

  it("falls back to credentialStore.list() when no modelRegistry/modelRuntime is present", async () => {
    const store = makeFakeCredentialStore();
    await store.modify("anthropic", async () => ({ type: "api_key", key: "sk-x" }));
    const session = makeFakeSession();
    const rpcRuntime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({
      port: port2 as any,
      runtime: rpcRuntime,
      credentialStore: store as any,
    });
    const client = new PiRpcClient(port1 as any);

    const providers = await client.sendListProviderApiKeys();
    expect(providers).toContain("anthropic");
  });

  it("fails loudly when credentialStore is not configured", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendListProviderApiKeys()).rejects.toThrow("credentialStore not configured");
  });
});
