/**
 * Unit tests for the `refresh_models` Pi RPC command (Task 12, live
 * model-catalog refresh).
 *
 * Covers:
 *  - Happy path: handler calls `modelRuntime.refresh()` and returns a
 *    summarized `RefreshModelsResult` (aborted + per-provider error messages
 *    flattened from the upstream `errors: ReadonlyMap<string, Error>`).
 *  - Not-configured throw path, consistent with sibling handlers
 *    (list_models, set_provider_api_key).
 *
 * Mocks: modelRuntime — no real Stronghold, OPFS, or network required.
 */
import { describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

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

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-refresh-models-test",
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

describe("refresh_models", () => {
  it("calls modelRuntime.refresh() and returns aborted:false with no errors when every provider refreshes cleanly", async () => {
    const refresh = vi.fn().mockResolvedValue({ aborted: false, errors: new Map() });
    const modelRuntime = { refresh, getModel: vi.fn().mockReturnValue(undefined) };
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    const result = await client.sendRefreshModels();

    expect(refresh).toHaveBeenCalledTimes(1);
    expect(result).toEqual({ aborted: false, errors: {} });
  });

  it("flattens the upstream errors Map into a plain Record<providerId, message>", async () => {
    const refresh = vi.fn().mockResolvedValue({
      aborted: false,
      errors: new Map([
        ["openai", new Error("Model refresh failed for openai: 503")],
        ["google", new Error("Credential store read failed for google")],
      ]),
    });
    const modelRuntime = { refresh, getModel: vi.fn().mockReturnValue(undefined) };
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    const result = await client.sendRefreshModels();

    expect(result).toEqual({
      aborted: false,
      errors: {
        openai: "Model refresh failed for openai: 503",
        google: "Credential store read failed for google",
      },
    });
  });

  it("surfaces aborted:true from the upstream result", async () => {
    const refresh = vi.fn().mockResolvedValue({ aborted: true, errors: new Map() });
    const modelRuntime = { refresh, getModel: vi.fn().mockReturnValue(undefined) };
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    const result = await client.sendRefreshModels();
    expect(result.aborted).toBe(true);
  });

  it("fails loudly when modelRuntime is not configured", async () => {
    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.sendRefreshModels()).rejects.toThrow("modelRuntime not configured");
  });
});
