/**
 * Unit tests for the custom_message_appended Pi RPC event wiring.
 *
 * When an extension calls ctx.ui.sendMessage() or when BeforeAgentStartEventResult
 * carries a message, the upstream agent calls
 * sessionManager.appendCustomMessageEntry() directly without emitting any
 * AgentSessionEvent. pi-rpc-server patches the method on the concrete
 * SessionManager instance and emits a custom_message_appended event so the
 * main thread learns about the injection.
 *
 * These tests verify:
 * 1. The event is emitted when appendCustomMessageEntry is called after server creation.
 * 2. The event carries entryId, customType, content, display, and details.
 * 3. display:false still emits the event (the main thread decides whether to render).
 * 4. The patch is idempotent (installing twice doesn't double-emit).
 * 5. A new session (rebind) also gets the interceptor installed.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { wrapPiForExtension, resetRegisteredRenderers } from "../src/agent/extension-host";
import type { Capability } from "../src/agent/extension-capabilities";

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
 * Create a minimal fake SessionManager with real appendCustomEntry and
 * appendCustomMessageEntry-like implementations that return generated IDs.
 * Both methods are replaceable by the interceptor patches.
 */
function makeFakeSessionManager() {
  return {
    getLeafId: vi.fn().mockReturnValue("leaf-1"),
    getSessionDir: vi.fn().mockReturnValue("/sessions"),
    // fileEntries is inspected by the hasAssistant guard in the force-persist
    // block. Default to empty (no assistant message) so force-persist runs.
    fileEntries: [] as Array<{ type: string; message?: { role?: string } }>,
    appendCustomEntry: vi.fn().mockImplementation((_customType: string, _data?: unknown) => {
      return `entry-${++entryIdCounter}`;
    }),
    appendCustomMessageEntry: vi.fn().mockImplementation(
      (
        _customType: string,
        _content: string | unknown[],
        _display: boolean,
        _details?: unknown,
      ) => {
        return `msg-entry-${++entryIdCounter}`;
      },
    ),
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

describe("pi-rpc-server: custom_message_appended", () => {
  beforeEach(() => {
    entryIdCounter = 0;
    resetRegisteredRenderers();
  });

  it("emits custom_message_appended when appendCustomMessageEntry is called on the session manager", async () => {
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

    // Simulate an extension calling ctx.ui.sendMessage() which internally
    // calls sessionManager.appendCustomMessageEntry.
    const entryId = session.sessionManager.appendCustomMessageEntry(
      "my_context",
      "Here is some context for the LLM",
      true,
      { source: "extension" },
    );

    await flushMicrotasks();

    const appended = receivedEvents.filter((e) => e.type === "custom_message_appended");
    expect(appended).toHaveLength(1);
    expect(appended[0]).toMatchObject({
      type: "custom_message_appended",
      entryId,
      customType: "my_context",
      content: "Here is some context for the LLM",
      display: true,
      details: { source: "extension" },
    });
  });

  it("emits custom_message_appended with display:false for hidden context messages", async () => {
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

    // display:false — LLM-context-only, the worker still emits the event so
    // the main thread can decide (it will skip the UI push, but the event fires).
    session.sessionManager.appendCustomMessageEntry(
      "hidden_context",
      "Secret system context",
      false,
    );

    await flushMicrotasks();

    const appended = receivedEvents.filter((e) => e.type === "custom_message_appended");
    expect(appended).toHaveLength(1);
    const ev = appended[0] as Extract<PiRpcEvent, { type: "custom_message_appended" }>;
    expect(ev.customType).toBe("hidden_context");
    expect(ev.display).toBe(false);
    // details omitted — normalised to null on the wire
    expect(ev.details).toBeNull();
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

    session.sessionManager.appendCustomMessageEntry("test_type", "content", true, { val: 1 });
    await flushMicrotasks();

    // Only the first server's port receives the event (patch installed once).
    // The second server sees the already-patched method; the patch sends to
    // the first port. This is acceptable: two servers on the same session is
    // not a production scenario. The key guarantee is no double-emit on port1.
    const appended1 = events1.filter((e) => e.type === "custom_message_appended");
    expect(appended1).toHaveLength(1);
    // port2 must receive zero custom_message_appended events — confirms the
    // patch was not re-installed on the second server's port.
    const appended2 = events2.filter((e) => e.type === "custom_message_appended");
    expect(appended2).toHaveLength(0);
  });

  it("force-persists by calling _rewriteFile and setting flushed=true when custom message is appended", async () => {
    const { port1: serverPort } = createInMemoryChannel();

    const rewriteFile = vi.fn();
    const fakeSmWithRewrite = {
      ...makeFakeSessionManager(),
      _rewriteFile: rewriteFile,
      flushed: false,
      // Simulate the real Pi SDK class name so the "fail loudly" branch is
      // taken for missing _rewriteFile on real instances, while the
      // force-persist branch is taken here because _rewriteFile is present.
      constructor: { name: "SessionManager" },
    };

    const session = makeFakeSession({ sessionManager: fakeSmWithRewrite });
    const runtime = makeFakeRuntime(session);

    createPiRpcServer({ port: serverPort, runtime });
    await flushMicrotasks();

    // Calling appendCustomMessageEntry should trigger the force-persist patch.
    session.sessionManager.appendCustomMessageEntry(
      "checklist",
      "test content",
      true,
      { items: [] },
    );

    expect(rewriteFile).toHaveBeenCalledOnce();
    expect(fakeSmWithRewrite.flushed).toBe(true);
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

    // Call appendCustomMessageEntry on the new session's sessionManager.
    const entryId = session2.sessionManager.appendCustomMessageEntry(
      "after_rebind",
      "context after rebind",
      true,
      { x: 42 },
    );
    await flushMicrotasks();

    const appended = receivedEvents.filter((e) => e.type === "custom_message_appended");
    expect(appended).toHaveLength(1);
    expect(appended[0]).toMatchObject({
      type: "custom_message_appended",
      entryId,
      customType: "after_rebind",
      content: "context after rebind",
      display: true,
      details: { x: 42 },
    });
  });

  it("sets hasSurface:true on custom_message_appended when a widget factory is registered for the type", async () => {
    // Register a widget factory for "checklist" into the module-level renderer
    // registry that the server's syncRenderers() pulls from. A stub Widget is
    // enough — hasRenderer() only checks the map has the key.
    // registerMessageRenderer is now ui-gated (Phase 3 capability scoping), so
    // the wrapper needs deps + a grant that includes "ui".
    const wrapped = wrapPiForExtension(
      "test",
      {} as never,
      { getHistory: () => [], registerCompactableType: () => {} },
      new Set<Capability>(["ui"]),
    );
    (wrapped as unknown as {
      registerMessageRenderer: (t: string, f: () => { render(): void; onAction(): void }) => void;
    }).registerMessageRenderer("checklist", () => ({ render() {}, onAction() {} }));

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

    session.sessionManager.appendCustomMessageEntry("checklist", "", true, { items: [] });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "custom_message_appended") as Extract<
      PiRpcEvent,
      { type: "custom_message_appended" }
    >;
    expect(ev.hasSurface).toBe(true);
  });

  it("sets hasSurface:false on custom_message_appended when no factory is registered for the type", async () => {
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

    session.sessionManager.appendCustomMessageEntry("no_factory_type", "", true, {});
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "custom_message_appended") as Extract<
      PiRpcEvent,
      { type: "custom_message_appended" }
    >;
    expect(ev.hasSurface).toBe(false);
  });
});
