/**
 * Unit tests for the `agent_settled` event pipeline (Task 11, Pi 0.80.4):
 *
 *   upstream AgentSession emits AgentSessionEvent { type: "agent_settled" }
 *     → session.subscribe(handleSessionEvent) in pi-rpc-server.ts
 *       → sendEvent(port, { type: "agent_settled" })
 *         → PiRpcClient receives the wire event
 *           → client.isSettled flips to true / client.onSettled(handler) fires
 *
 * Modeled on the "C. handleSessionEvent — message lifecycle wire shapes"
 * section of pi-rpc-wire-contracts.test.ts: route a simulated upstream event
 * through the real session-event subscriber (captured from the fake
 * session's `subscribe` mock) rather than hand-crafting the wire event.
 */
import { describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { PiRpcClient } from "../src/pi-rpc/client";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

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

function flushMicrotasks(): Promise<void> {
  return new Promise<void>((resolve) => queueMicrotask(resolve));
}

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-settled-test",
    messages: [],
    sessionManager: { getLeafId: vi.fn().mockReturnValue("leaf-1"), getSessionDir: vi.fn() },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn(),
    abort: vi.fn(),
    setModel: vi.fn(),
    setSessionName: vi.fn(),
    compact: vi.fn(),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn(),
    followUp: vi.fn(),
    clearQueue: vi.fn(),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn(),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({}),
    exportToJsonl: vi.fn(),
    exportToHtml: vi.fn(),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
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

/**
 * Create a server + client pair, capturing the session-event handler that
 * createPiRpcServer installed via session.subscribe(), so tests can simulate
 * upstream AgentSessionEvents directly (same pattern as
 * pi-rpc-wire-contracts.test.ts's setupServerClient).
 */
function setupServerClient(session: ReturnType<typeof makeFakeSession>) {
  const { port1, port2 } = createInMemoryChannel();
  const runtime = makeFakeRuntime(session);

  let sessionEventHandler: ((event: unknown) => void) | undefined;
  (session.subscribe as ReturnType<typeof vi.fn>).mockImplementation((handler: (event: unknown) => void) => {
    sessionEventHandler = handler;
    return () => {};
  });

  createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
  const client = new PiRpcClient(port1 as any);

  const receivedEvents: PiRpcEvent[] = [];
  client.subscribe((ev) => receivedEvents.push(ev));

  return { client, receivedEvents, sessionEventHandler: sessionEventHandler!, runtime };
}

describe("agent_settled — upstream subscription emits the wire event", () => {
  it("dispatching an upstream agent_settled event emits a wire agent_settled event with no extra fields", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    // Real upstream shape (agent-session.d.ts): { type: "agent_settled" } — no
    // extra fields, unlike agent_end (messages/willRetry).
    sessionEventHandler({ type: "agent_settled" });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "agent_settled");
    expect(ev).toBeDefined();
    expect(ev).toEqual({ type: "agent_settled" });
  });

  it("agent_settled arrives strictly after agent_end when both are emitted in upstream order", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "agent_start" });
    await flushMicrotasks();
    sessionEventHandler({ type: "agent_end", messages: [{ role: "assistant" }], willRetry: false });
    await flushMicrotasks();
    sessionEventHandler({ type: "agent_settled" });
    await flushMicrotasks();

    const types = receivedEvents.map((e) => e.type);
    const endIdx = types.indexOf("agent_end");
    const settledIdx = types.indexOf("agent_settled");
    expect(endIdx).toBeGreaterThanOrEqual(0);
    expect(settledIdx).toBeGreaterThan(endIdx);
  });
});

describe("PiRpcClient — agent_settled client surface", () => {
  it("isSettled starts true (no turn has started yet)", async () => {
    const session = makeFakeSession();
    const { client } = setupServerClient(session);
    expect(client.isSettled).toBe(true);
  });

  it("isSettled flips false on agent_start and back to true on agent_settled", async () => {
    const session = makeFakeSession();
    const { client, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "agent_start" });
    await flushMicrotasks();
    expect(client.isSettled).toBe(false);

    sessionEventHandler({ type: "agent_settled" });
    await flushMicrotasks();
    expect(client.isSettled).toBe(true);
  });

  it("isSettled stays false across agent_end when agent_settled has not yet arrived (queued follow-up)", async () => {
    const session = makeFakeSession();
    const { client, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "agent_start" });
    await flushMicrotasks();
    sessionEventHandler({ type: "agent_end", messages: [], willRetry: false });
    await flushMicrotasks();

    // agent_end alone must NOT mark the client settled — that's the whole
    // point of the strictly-later agent_settled signal.
    expect(client.isSettled).toBe(false);
  });

  it("onSettled fires the handler when agent_settled arrives", async () => {
    const session = makeFakeSession();
    const { client, sessionEventHandler } = setupServerClient(session);

    const handler = vi.fn();
    client.onSettled(handler);

    sessionEventHandler({ type: "agent_settled" });
    await flushMicrotasks();

    expect(handler).toHaveBeenCalledOnce();
  });

  it("onSettled does not fire for agent_end alone", async () => {
    const session = makeFakeSession();
    const { client, sessionEventHandler } = setupServerClient(session);

    const handler = vi.fn();
    client.onSettled(handler);

    sessionEventHandler({ type: "agent_end", messages: [], willRetry: false });
    await flushMicrotasks();

    expect(handler).not.toHaveBeenCalled();
  });

  it("onSettled's returned unsubscribe stops further delivery", async () => {
    const session = makeFakeSession();
    const { client, sessionEventHandler } = setupServerClient(session);

    const handler = vi.fn();
    const unsubscribe = client.onSettled(handler);
    unsubscribe();

    sessionEventHandler({ type: "agent_settled" });
    await flushMicrotasks();

    expect(handler).not.toHaveBeenCalled();
  });
});
