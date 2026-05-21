/**
 * Unit tests for Item 1 (image attachment Pi RPC gap) and Item 2 (agent_end.willRetry).
 *
 * Item 1: PromptCommand.images is forwarded to AgentSession.prompt() with resizeImage.
 * Item 2: agent_end translator surfaces willRetry; ChatView keeps isStreaming when willRetry=true.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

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

// Mock resizeImage to return null (Photon unavailable in test env) — the server
// falls back to the original image bytes in that case.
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
// Item 1: image attachment forwarding
// ---------------------------------------------------------------------------

describe("Item 1: image attachment Pi RPC gap", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("sendPrompt without images calls currentSession.prompt with no options", async () => {
    // Capture spy BEFORE server construction — applySessionGuards wraps prompt
    // with a new function; the spy is still called via bind but we need the
    // original reference to assert on it.
    const promptSpy = session.prompt;
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("hello world");
    // Wait for the async guard wrapper to invoke the original
    await new Promise((r) => setTimeout(r, 20));

    expect(promptSpy).toHaveBeenCalledWith("hello world", undefined);
  });

  it("sendPrompt with images forwards image array to session.prompt", async () => {
    const promptSpy = session.prompt;
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const images = [{ type: "image" as const, mimeType: "image/png", data: "abc123" }];
    await client.sendPrompt("describe this image", images);
    await new Promise((r) => setTimeout(r, 20));

    expect(promptSpy).toHaveBeenCalledWith(
      "describe this image",
      // resizeImage returns null (Photon unavailable) → original bytes used
      { images: [{ type: "image", mimeType: "image/png", data: "abc123" }] },
    );
  });

  it("sendPrompt with multiple images forwards all of them", async () => {
    const promptSpy = session.prompt;
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const images = [
      { type: "image" as const, mimeType: "image/jpeg", data: "img1data" },
      { type: "image" as const, mimeType: "image/png", data: "img2data" },
    ];
    await client.sendPrompt("compare these", images);
    await new Promise((r) => setTimeout(r, 20));

    const call = promptSpy.mock.calls[0] as [string, { images: unknown[] }];
    expect(call[1]?.images).toHaveLength(2);
  });
});

// ---------------------------------------------------------------------------
// Item 2: agent_end.willRetry translator
// ---------------------------------------------------------------------------

describe("Item 2: agent_end.willRetry Pi RPC event", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("agent_end event with willRetry=false has willRetry false in Pi RPC", async () => {
    const received: PiRpcEvent[] = [];
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => received.push(ev));

    // Simulate the upstream agent_end event with willRetry=false
    const subscribeCall = session.subscribe.mock.calls[0] as [(event: unknown) => void];
    const handler = subscribeCall[0];
    handler({ type: "agent_end", messages: [], willRetry: false });

    // Let microtasks settle
    await new Promise((r) => setTimeout(r, 20));

    const agentEnd = received.find((e) => e.type === "agent_end") as Extract<PiRpcEvent, { type: "agent_end" }> | undefined;
    expect(agentEnd).toBeDefined();
    expect(agentEnd?.willRetry).toBe(false);
  });

  it("agent_end event with willRetry=true has willRetry true in Pi RPC", async () => {
    const received: PiRpcEvent[] = [];
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => received.push(ev));

    const subscribeCall = session.subscribe.mock.calls[0] as [(event: unknown) => void];
    const handler = subscribeCall[0];
    handler({ type: "agent_end", messages: [{ role: "assistant" }], willRetry: true });

    await new Promise((r) => setTimeout(r, 20));

    const agentEnd = received.find((e) => e.type === "agent_end") as Extract<PiRpcEvent, { type: "agent_end" }> | undefined;
    expect(agentEnd).toBeDefined();
    expect(agentEnd?.willRetry).toBe(true);
    expect(agentEnd?.messageCount).toBe(1);
  });

  it("agent_end without willRetry field defaults to false", async () => {
    const received: PiRpcEvent[] = [];
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => received.push(ev));

    const subscribeCall = session.subscribe.mock.calls[0] as [(event: unknown) => void];
    const handler = subscribeCall[0];
    // Omit willRetry entirely — simulates older upstream version
    handler({ type: "agent_end", messages: [] });

    await new Promise((r) => setTimeout(r, 20));

    const agentEnd = received.find((e) => e.type === "agent_end") as Extract<PiRpcEvent, { type: "agent_end" }> | undefined;
    expect(agentEnd?.willRetry).toBe(false);
  });
});
