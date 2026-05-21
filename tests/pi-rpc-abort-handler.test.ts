/**
 * Unit tests for Item 3: AgentSessionConfig.abortHandler hook.
 *
 * Verifies that bindExtensions is called with an abortHandler, and that
 * the handler fires (logs) when invoked.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

// ---------------------------------------------------------------------------
// Module mocks
// ---------------------------------------------------------------------------

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@earendil-works/pi-coding-agent", async (importOriginal) => {
  const original = await importOriginal<typeof import("@earendil-works/pi-coding-agent")>();
  return {
    ...original,
    resizeImage: vi.fn().mockResolvedValue(null),
  };
});

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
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
    clearQueue: vi.fn().mockReturnValue({ steering: [], followUp: [] }),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue({ model: { id: "next" }, thinkingLevel: "off", isScoped: false }),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({ sessionId: "sess-001", totalMessages: 0 }),
    exportToJsonl: vi.fn().mockReturnValue("/sessions/export.jsonl"),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    bindExtensions: vi.fn().mockResolvedValue(undefined),
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue(undefined),
      getDefaultProvider: vi.fn().mockReturnValue(undefined),
      getDefaultThinkingLevel: vi.fn().mockReturnValue(undefined),
      getCompactionEnabled: vi.fn().mockReturnValue(false),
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

describe("Item 3: abortHandler hook in bindExtensions", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("bindExtensions is called with an abortHandler", async () => {
    const { port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    // Give the async bindExtensions call time to resolve
    await new Promise((r) => setTimeout(r, 20));

    expect(session.bindExtensions).toHaveBeenCalled();
    const callArgs = (session.bindExtensions as ReturnType<typeof vi.fn>).mock.calls[0]?.[0] as
      | { abortHandler?: unknown }
      | undefined;
    expect(typeof callArgs?.abortHandler).toBe("function");
  });

  it("abortHandler logs when called", async () => {
    const consoleSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    const { port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    await new Promise((r) => setTimeout(r, 20));

    const callArgs = (session.bindExtensions as ReturnType<typeof vi.fn>).mock.calls[0]?.[0] as
      | { abortHandler?: () => void }
      | undefined;
    expect(callArgs?.abortHandler).toBeDefined();

    // Invoke the handler and assert it logs
    callArgs!.abortHandler!();
    expect(consoleSpy).toHaveBeenCalledWith("[pidroid] agent aborted");

    consoleSpy.mockRestore();
  });
});
