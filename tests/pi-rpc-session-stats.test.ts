/**
 * Bug 1: get_session_stats wire mismatch
 *
 * Verifies that the get_session_stats handler returns the PiDroid-shaped
 * WireSessionStats (fields expected by Footer) rather than the upstream
 * AgentSession.getSessionStats() raw shape.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { WireSessionStats } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

// ---------------------------------------------------------------------------
// node-fs stub mock
// ---------------------------------------------------------------------------
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array([72, 101, 108, 108, 111])),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeUpstreamStats(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    userMessages: 3,
    assistantMessages: 3,
    toolCalls: 1,
    toolResults: 1,
    totalMessages: 7,
    tokens: { input: 1000, output: 500, cacheRead: 100, cacheWrite: 50, total: 1650 },
    cost: 0.0025,
    contextUsage: { tokens: 1650, contextWindow: 20000, percent: 8.25 },
    ...overrides,
  };
}

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    sessionName: "my-project",
    messages: [],
    thinkingLevel: "low",
    model: {
      id: "claude-haiku-4-5",
      name: "Claude Haiku 4.5",
      provider: "anthropic",
      contextWindow: 200000,
    },
    sessionManager: {
      getLeafId: vi.fn().mockReturnValue("entry-leaf-1"),
      getSessionDir: vi.fn().mockReturnValue("/sessions"),
      getEntries: vi.fn().mockReturnValue([]),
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
    clearQueue: vi.fn().mockReturnValue({ steering: [], followUp: [] }),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue(makeUpstreamStats()),
    exportToJsonl: vi.fn().mockReturnValue("/sessions/export.jsonl"),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue("claude-haiku-4-5"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("low"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(false),
    },
    ...overrides,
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
// Tests
// ---------------------------------------------------------------------------

describe("get_session_stats — PiDroid wire shape", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("returns PiDroid SessionStats fields (not upstream raw shape)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);

    // Fields that Footer renders — must all be present and correctly typed
    expect(typeof stats.tokenCount).toBe("number");
    expect(typeof stats.contextWindowSize).toBe("number");
    expect(typeof stats.contextPct).toBe("number");
    expect(typeof stats.model).toBe("string");
    expect(typeof stats.thinkingLevel).toBe("string");
    expect(typeof stats.cwd).toBe("string");
  });

  it("maps upstream token total to tokenCount", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);
    expect(stats.tokenCount).toBe(1650);
  });

  it("maps contextUsage.percent to contextPct (rounded integer)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);
    // percent: 8.25 → rounded 8
    expect(stats.contextPct).toBe(8);
  });

  it("uses model.name as the model string (human-readable display name)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);
    // model.name = "Claude Haiku 4.5" — not the raw id
    expect(stats.model).toBe("Claude Haiku 4.5");
  });

  it("includes session name from currentSession.sessionName", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);
    expect(stats.sessionName).toBe("my-project");
  });

  it("sets gitBranch to undefined (PiDroid has no git)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);
    expect(stats.gitBranch).toBeUndefined();
  });

  it("falls back to contextWindow from model when contextUsage is absent", async () => {
    session.getSessionStats = vi.fn().mockReturnValue(
      makeUpstreamStats({ contextUsage: undefined }),
    );
    session.model = { id: "claude-opus-4-5", name: "Claude Opus 4.5", provider: "anthropic", contextWindow: 100000 };

    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as any);
    expect(stats.contextWindowSize).toBe(100000);
    // tokenCount/contextWindow so contextPct = 1650/100000 ≈ 2%
    expect(stats.contextPct).toBe(0); // contextUsage absent → 0
  });

  it("does not return upstream fields like sessionFile or totalMessages", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const stats = await client.sendWithResult<Record<string, unknown>>({ type: "get_session_stats" } as any);
    expect(stats).not.toHaveProperty("sessionFile");
    expect(stats).not.toHaveProperty("totalMessages");
    expect(stats).not.toHaveProperty("tokens");
  });
});
