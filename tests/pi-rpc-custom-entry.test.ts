/**
 * Unit tests for the custom_entry_appended Pi RPC event wiring.
 *
 * When an extension calls pi.appendEntry(type, data) in the worker,
 * the call reaches sessionManager.appendCustomEntry(). Since upstream emits
 * no AgentSessionEvent for this operation, pi-rpc-server patches the method
 * on the concrete SessionManager instance to intercept the call and forward
 * a custom_entry_appended event to the main thread.
 *
 * These tests verify:
 * 1. The event is emitted when appendCustomEntry is called after server creation.
 * 2. The event carries the entry id, customType, and data.
 * 3. The patch is idempotent (installing twice doesn't double-emit).
 * 4. A new session (rebind) also gets the interceptor installed.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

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

/** Counter for generating unique entry IDs in fakes. */
let entryIdCounter = 0;

/**
 * Create a minimal fake SessionManager with a real appendCustomEntry-like
 * implementation that returns generated IDs.  The method is replaceable by
 * the interceptor patch.
 */
function makeFakeSessionManager() {
  return {
    getLeafId: vi.fn().mockReturnValue("leaf-1"),
    getSessionDir: vi.fn().mockReturnValue("/sessions"),
    appendCustomEntry: vi.fn().mockImplementation((_customType: string, _data?: unknown) => {
      return `entry-${++entryIdCounter}`;
    }),
  } as any;
}

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: makeFakeSessionManager(),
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
    getSessionStats: vi.fn().mockReturnValue({ sessionId: "sess-001", totalMessages: 0 }),
    exportToJsonl: vi.fn().mockReturnValue("/sessions/export.jsonl"),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    modelRegistry: { getAvailable: vi.fn().mockReturnValue([]) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue("claude-opus"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("medium"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(false),
    },
    ...overrides,
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  let rebindCallback: ((s: unknown) => Promise<void>) | undefined;
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn((cb) => { rebindCallback = cb; }),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
    _triggerRebind: async (newSession: unknown) => {
      if (rebindCallback) await rebindCallback(newSession);
    },
  } as any;
}

/** Wait for all pending microtasks to flush. */
function flushMicrotasks(): Promise<void> {
  return new Promise<void>((resolve) => queueMicrotask(resolve));
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("pi-rpc-server: custom_entry_appended", () => {
  beforeEach(() => {
    entryIdCounter = 0;
  });

  it("emits custom_entry_appended when appendCustomEntry is called on the session manager", async () => {
    const { port1: serverPort, port2: clientPort } = createInMemoryChannel();

    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    // Capture events by observing what comes out of the server port (serverPort.postMessage
    // delivers to clientPort.onmessage).
    clientPort.onmessage = ({ data }) => {
      if (data && typeof data === "object" && "type" in (data as object)) {
        receivedEvents.push(data as PiRpcEvent);
      }
    };

    createPiRpcServer({ port: serverPort, runtime });

    // Wait for worker_ready to be delivered.
    await flushMicrotasks();

    // Simulate an extension calling pi.appendEntry("my_widget", { count: 3 })
    // which internally calls session.sessionManager.appendCustomEntry.
    const entryId = session.sessionManager.appendCustomEntry("my_widget", { count: 3 });

    // Wait for the microtask that delivers the event.
    await flushMicrotasks();

    const appended = receivedEvents.filter((e) => e.type === "custom_entry_appended");
    expect(appended).toHaveLength(1);
    expect(appended[0]).toMatchObject({
      type: "custom_entry_appended",
      entryId,
      customType: "my_widget",
      data: { count: 3 },
    });
  });

  it("emits custom_entry_appended with null data when data is omitted", async () => {
    const { port1: serverPort, port2: clientPort } = createInMemoryChannel();

    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    clientPort.onmessage = ({ data }) => {
      if (data && typeof data === "object" && "type" in (data as object)) {
        receivedEvents.push(data as PiRpcEvent);
      }
    };

    createPiRpcServer({ port: serverPort, runtime });
    await flushMicrotasks();

    session.sessionManager.appendCustomEntry("bookmark");
    await flushMicrotasks();

    const appended = receivedEvents.filter((e) => e.type === "custom_entry_appended");
    expect(appended).toHaveLength(1);
    const ev = appended[0] as Extract<PiRpcEvent, { type: "custom_entry_appended" }>;
    expect(ev.customType).toBe("bookmark");
    // undefined data is normalised to null on the wire
    expect(ev.data).toBeNull();
  });

  it("does not double-patch if createPiRpcServer is called twice on the same session manager", async () => {
    const { port1: serverPort1, port2: clientPort1 } = createInMemoryChannel();
    const { port1: serverPort2, port2: clientPort2 } = createInMemoryChannel();

    const session = makeFakeSession();
    const runtime1 = makeFakeRuntime(session);
    // Both servers share the same session/sessionManager
    const runtime2 = makeFakeRuntime(session);

    const events1: PiRpcEvent[] = [];
    const events2: PiRpcEvent[] = [];
    clientPort1.onmessage = ({ data }) => {
      if (data && typeof data === "object" && "type" in (data as object))
        events1.push(data as PiRpcEvent);
    };
    clientPort2.onmessage = ({ data }) => {
      if (data && typeof data === "object" && "type" in (data as object))
        events2.push(data as PiRpcEvent);
    };

    createPiRpcServer({ port: serverPort1, runtime: runtime1 });
    createPiRpcServer({ port: serverPort2, runtime: runtime2 });
    await flushMicrotasks();

    session.sessionManager.appendCustomEntry("test_type", { val: 1 });
    await flushMicrotasks();

    // Only the first server's port receives the event (patch installed once).
    // The second server sees the already-patched method but the patch sends to
    // the first port.  This is acceptable: two servers on the same session is
    // not a production scenario.  The key guarantee is no double-emit on port1.
    const appended1 = events1.filter((e) => e.type === "custom_entry_appended");
    expect(appended1).toHaveLength(1);
  });

  it("installs the interceptor on the new session after rebind", async () => {
    const { port1: serverPort, port2: clientPort } = createInMemoryChannel();

    const session1 = makeFakeSession();
    const runtime = makeFakeRuntime(session1);

    const receivedEvents: PiRpcEvent[] = [];
    clientPort.onmessage = ({ data }) => {
      if (data && typeof data === "object" && "type" in (data as object))
        receivedEvents.push(data as PiRpcEvent);
    };

    createPiRpcServer({ port: serverPort, runtime });
    await flushMicrotasks();

    // Simulate a session switch — create a new session with a fresh sessionManager.
    const session2 = makeFakeSession();
    await runtime._triggerRebind(session2);
    await flushMicrotasks();

    // Call appendCustomEntry on the new session's sessionManager.
    const entryId = session2.sessionManager.appendCustomEntry("after_rebind", { x: 42 });
    await flushMicrotasks();

    const appended = receivedEvents.filter((e) => e.type === "custom_entry_appended");
    expect(appended).toHaveLength(1);
    expect(appended[0]).toMatchObject({
      type: "custom_entry_appended",
      entryId,
      customType: "after_rebind",
      data: { x: 42 },
    });
  });
});
