/**
 * Phase 4a integration tests for queue / retry / model commands:
 * steer, set_auto_retry, cycle_model, clear_queue, and related.
 *
 * Uses the same fake runtime pattern as pi-rpc-sessions.test.ts.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

// ---------------------------------------------------------------------------
// node-fs stub mock
// ---------------------------------------------------------------------------
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: {
      getLeafId: vi.fn().mockReturnValue("entry-leaf-1"),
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
    cycleModel: vi.fn().mockResolvedValue({ model: { id: "next-model" }, thinkingLevel: "off", isScoped: false }),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn().mockReturnValue("low"),
    getSessionStats: vi.fn().mockReturnValue({ sessionId: "sess-001", totalMessages: 0 }),
    exportToJsonl: vi.fn().mockReturnValue("/sessions/export.jsonl"),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    settingsManager: {
      setDefaultThinkingLevel: vi.fn(),
    },
    modelRegistry: {
      getAvailable: vi.fn().mockReturnValue([]),
    },
    extensionRunner: {
      onError: vi.fn().mockReturnValue(() => {}),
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

describe("pi-rpc-server (queue / retry / model commands)", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("steer calls currentSession.steer(message)", async () => {
    // Save original spy BEFORE server construction, since applySessionGuards
    // replaces steer/followUp/prompt with wrapper functions (not spies).
    const steerSpy = session.steer;
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.steer("please stop and reconsider");
    expect(steerSpy).toHaveBeenCalledWith("please stop and reconsider");
  });

  it("follow_up calls currentSession.followUp(message)", async () => {
    // Save original spy BEFORE applySessionGuards wraps followUp.
    const followUpSpy = session.followUp;
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.followUp("and also do this");
    expect(followUpSpy).toHaveBeenCalledWith("and also do this");
  });

  it("set_auto_retry(true) calls currentSession.setAutoRetryEnabled(true)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setAutoRetry(true);
    expect(session.setAutoRetryEnabled).toHaveBeenCalledWith(true);
  });

  it("set_auto_retry(false) calls currentSession.setAutoRetryEnabled(false)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setAutoRetry(false);
    expect(session.setAutoRetryEnabled).toHaveBeenCalledWith(false);
  });

  it("abort_retry calls currentSession.abortRetry()", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.abortRetry();
    expect(session.abortRetry).toHaveBeenCalled();
  });

  it("cycle_model calls currentSession.cycleModel() with no direction", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.cycleModel();
    expect(session.cycleModel).toHaveBeenCalledWith(undefined);
  });

  it("cycle_model calls currentSession.cycleModel('backward')", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.cycleModel("backward");
    expect(session.cycleModel).toHaveBeenCalledWith("backward");
  });

  it("clear_queue calls currentSession.clearQueue()", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.clearQueue();
    expect(session.clearQueue).toHaveBeenCalled();
  });

  it("set_steering_mode calls currentSession.setSteeringMode(mode)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setSteeringMode("one-at-a-time");
    expect(session.setSteeringMode).toHaveBeenCalledWith("one-at-a-time");
  });

  it("set_follow_up_mode calls currentSession.setFollowUpMode(mode)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setFollowUpMode("all");
    expect(session.setFollowUpMode).toHaveBeenCalledWith("all");
  });

  it("set_thinking_level calls currentSession.setThinkingLevel(level)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setThinkingLevel("medium");
    expect(session.setThinkingLevel).toHaveBeenCalledWith("medium");
  });

  it("cycle_thinking_level calls currentSession.cycleThinkingLevel()", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.cycleThinkingLevel();
    expect(session.cycleThinkingLevel).toHaveBeenCalled();
  });

  it("get_available_models returns model list from options.modelRegistry.getAvailable()", async () => {
    const { port1, port2 } = createInMemoryChannel();
    // get_available_models reads the shared ModelRegistry passed via server
    // options (not currentSession.modelRegistry, which no longer exists post
    // ModelRuntime migration) — global auth in PiDroid makes this equivalent.
    const modelRegistry = {
      getAvailable: vi.fn().mockReturnValue([{ id: "claude-opus", provider: "anthropic" }]),
    };
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", modelRegistry: modelRegistry as any });
    const client = new PiRpcClient(port1 as any);

    const models = await client.getAvailableModels<{ id: string }[]>();
    expect(models).toHaveLength(1);
    expect(models[0]!.id).toBe("claude-opus");
  });

  it("prompt is forwarded to currentSession.prompt(message)", async () => {
    // Save original spy BEFORE applySessionGuards wraps prompt.
    const promptSpy = session.prompt;
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("hello session");
    // applySessionGuards wraps prompt; the spy is still the underlying mock.
    // No images were passed, so the second arg is undefined (from prompt handler).
    expect(promptSpy).toHaveBeenCalledWith("hello session", undefined);
  });

  it("abort is forwarded to currentSession.abort()", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.abort();
    expect(session.abort).toHaveBeenCalled();
  });

  it("clone calls runtime.fork with the leaf id and position='at'", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.clone();
    expect(runtime.fork).toHaveBeenCalledWith("entry-leaf-1", { position: "at" });
  });

  it("translates auto_retry_start and auto_retry_end events", async () => {
    const { port1, port2 } = createInMemoryChannel();

    let sessionSubscriber: ((event: unknown) => void) | undefined;
    session.subscribe = vi.fn((cb) => {
      sessionSubscriber = cb;
      return () => {};
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    sessionSubscriber!({
      type: "auto_retry_start",
      attempt: 1,
      maxAttempts: 3,
      delayMs: 500,
      errorMessage: "overloaded",
    });
    sessionSubscriber!({
      type: "auto_retry_end",
      success: true,
      attempt: 1,
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const start = events.find((e) => e.type === "auto_retry_start") as any;
    expect(start).toBeDefined();
    expect(start.attempt).toBe(1);
    expect(start.maxAttempts).toBe(3);
    expect(start.delayMs).toBe(500);
    expect(start.errorMessage).toBe("overloaded");

    const end = events.find((e) => e.type === "auto_retry_end") as any;
    expect(end).toBeDefined();
    expect(end.success).toBe(true);
    expect(end.attempt).toBe(1);
  });

  it("translates queue_update events", async () => {
    const { port1, port2 } = createInMemoryChannel();

    let sessionSubscriber: ((event: unknown) => void) | undefined;
    session.subscribe = vi.fn((cb) => {
      sessionSubscriber = cb;
      return () => {};
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    sessionSubscriber!({
      type: "queue_update",
      steering: ["steer message a"],
      followUp: [],
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const evt = events.find((e) => e.type === "queue_update") as any;
    expect(evt).toBeDefined();
    expect(evt.steering).toEqual(["steer message a"]);
    expect(evt.followUp).toEqual([]);
  });
});
