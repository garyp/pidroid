/**
 * Wire-shape contract tests for Pi RPC handlers.
 *
 * These tests verify that Pi RPC handlers produce the correct wire shape for
 * PiDroid's declared interface types. The pattern is:
 *
 * 1. Build upstream inputs using real/in-memory fakes (not hand-crafted fixtures
 *    that mirror the wire shape).
 * 2. Route them through the handler path (createPiRpcServer + session event
 *    callbacks).
 * 3. Assert every field declared in PiRpcEvent / PiRpcResponse wire types is
 *    present with the correct type.
 *
 * Handlers covered (prioritised by transformation risk):
 *
 *   A. get_current_settings → CurrentSettingsResult
 *      Wraps five SettingsManager getters; easy to accidentally drop one field
 *      or map a getter to the wrong key.
 *
 *   B. translateAssistantMessageEvent → MessageDelta (all variants)
 *      The upstream AssistantMessageEvent type uses "toolcall_delta" but the
 *      wire type declares "toolcall_input_delta" — a rename that TypeScript
 *      can't catch across the `(evt as any)` cast. toolcall_end also extracts
 *      id/name from a nested `toolCall` object.
 *
 *   C. handleSessionEvent for message lifecycle:
 *      message_start, message_update, message_end, agent_start, agent_end.
 *      All go through the event-subscriber path; each one has a declared wire
 *      shape.
 *
 *   D. custom_entry_appended wire shape
 *      entryId, customType, and data fields must match the PiRpcEvent union.
 *
 *   E. custom_message_appended wire shape
 *      entryId, customType, content, display, and details fields.
 *
 * Note: get_session_stats, list_models, list/get/set/remove_provider_api_key,
 * refresh_models already have dedicated wire-shape tests in:
 *   tests/pi-rpc-session-stats.test.ts
 *   tests/pi-rpc-server-api-key.test.ts
 *   tests/pi-rpc-server-refresh-models.test.ts
 */

import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { CurrentSettingsResult, MessageDelta, PiRpcEvent } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

// ---------------------------------------------------------------------------
// Module mocks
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
// Shared helpers
// ---------------------------------------------------------------------------

/** Flush the microtask queue so in-memory channel deliveries complete. */
function flushMicrotasks(): Promise<void> {
  return new Promise<void>((resolve) => queueMicrotask(resolve));
}

let entryIdCounter = 0;

function makeFakeSessionManager() {
  return {
    getLeafId: vi.fn().mockReturnValue("leaf-1"),
    getSessionDir: vi.fn().mockReturnValue("/sessions"),
    // fileEntries is inspected by the hasAssistant guard in the force-persist
    // block. Default to empty (no assistant message) so force-persist runs.
    fileEntries: [] as Array<{ type: string; message?: { role?: string } }>,
    appendCustomEntry: vi.fn().mockImplementation((_type: string, _data?: unknown) => {
      return `entry-${++entryIdCounter}`;
    }),
    appendCustomMessageEntry: vi.fn().mockImplementation(
      (_type: string, _content: string | unknown[], _display: boolean, _details?: unknown) => {
        return `msg-entry-${++entryIdCounter}`;
      },
    ),
  } as unknown as {
    getLeafId: ReturnType<typeof vi.fn>;
    getSessionDir: ReturnType<typeof vi.fn>;
    fileEntries: Array<{ type: string; message?: { role?: string } }>;
    appendCustomEntry: ReturnType<typeof vi.fn>;
    appendCustomMessageEntry: ReturnType<typeof vi.fn>;
  };
}

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-wire-test",
    sessionName: "my-project",
    messages: [],
    thinkingLevel: "low",
    model: {
      id: "claude-haiku-4-5",
      name: "Claude Haiku 4.5",
      provider: "anthropic",
      contextWindow: 200000,
    },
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
    getSessionStats: vi.fn().mockReturnValue({
      tokens: { input: 100, output: 50, total: 150 },
      cost: 0.001,
      contextUsage: { tokens: 150, contextWindow: 200000, percent: 0.075 },
    }),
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
  let rebindCallback: ((s: unknown) => Promise<void>) | undefined;
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn((cb: ((s: unknown) => Promise<void>) | undefined) => {
      rebindCallback = cb;
    }),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
    _triggerRebind: async (newSession: unknown) => {
      if (rebindCallback) await rebindCallback(newSession);
    },
  } as any;
}

/**
 * Create a server + client pair and capture all events received on the client side.
 * Returns the captured events array, the session-event handler extracted from the
 * subscribe() call, and the client.
 */
function setupServerClient(session: ReturnType<typeof makeFakeSession>, opts?: {
  authStorage?: unknown;
  modelRegistry?: unknown;
  settingsStorage?: unknown;
}) {
  const { port1, port2 } = createInMemoryChannel();
  const runtime = makeFakeRuntime(session);

  // Capture the session-event subscriber installed by createPiRpcServer.
  // subscribe() is called once with a handler; we stash it for test use.
  let sessionEventHandler: ((event: unknown) => void) | undefined;
  const originalSubscribe = session.subscribe as ReturnType<typeof vi.fn>;
  originalSubscribe.mockImplementation((handler: (event: unknown) => void) => {
    sessionEventHandler = handler;
    return () => {};
  });

  createPiRpcServer({
    port: port2 as any,
    runtime,
    ...(opts?.authStorage ? { authStorage: opts.authStorage as any } : {}),
    ...(opts?.modelRegistry ? { modelRegistry: opts.modelRegistry as any } : {}),
    ...(opts?.settingsStorage ? { settingsStorage: opts.settingsStorage as any } : {}),
  });
  const client = new PiRpcClient(port1 as any);

  const receivedEvents: PiRpcEvent[] = [];
  client.subscribe((ev) => receivedEvents.push(ev));

  return { client, receivedEvents, sessionEventHandler: sessionEventHandler!, runtime };
}

// ---------------------------------------------------------------------------
// A. get_current_settings → CurrentSettingsResult wire shape
// ---------------------------------------------------------------------------

describe("get_current_settings — CurrentSettingsResult wire shape", () => {
  beforeEach(() => { entryIdCounter = 0; });

  it("returns all six declared fields from SettingsManager getters + settingsStorage", async () => {
    const session = makeFakeSession();
    const settingsStorage = {
      getPreferHardwareModels: vi.fn().mockReturnValue(false),
      setPreferHardwareModels: vi.fn(),
    };
    const { client } = setupServerClient(session, { settingsStorage });

    const result = await client.getCurrentSettings();

    // All six CurrentSettingsResult fields must be present and correctly typed.
    expect(typeof result.defaultModel).toBe("string");
    expect(typeof result.defaultProvider).toBe("string");
    expect(typeof result.defaultThinkingLevel).toBe("string");
    expect(typeof result.autoCompaction).toBe("boolean");
    expect(typeof result.autoRetry).toBe("boolean");
    expect(typeof result.preferHardwareAcceleratedModels).toBe("boolean");
  });

  it("maps getPreferHardwareModels() to preferHardwareAcceleratedModels field", async () => {
    const session = makeFakeSession();
    const settingsStorage = {
      getPreferHardwareModels: vi.fn().mockReturnValue(true),
      setPreferHardwareModels: vi.fn(),
    };
    const { client } = setupServerClient(session, { settingsStorage });

    const result = await client.getCurrentSettings();
    expect(settingsStorage.getPreferHardwareModels).toHaveBeenCalled();
    expect(result.preferHardwareAcceleratedModels).toBe(true);
  });

  it("maps getDefaultModel() to defaultModel field (not raw id)", async () => {
    const session = makeFakeSession();
    (session.settingsManager.getDefaultModel as ReturnType<typeof vi.fn>).mockReturnValue("claude-opus-4-5");

    const { client } = setupServerClient(session);
    const result = await client.getCurrentSettings();
    expect(result.defaultModel).toBe("claude-opus-4-5");
  });

  it("maps getDefaultProvider() to defaultProvider field", async () => {
    const session = makeFakeSession();
    (session.settingsManager.getDefaultProvider as ReturnType<typeof vi.fn>).mockReturnValue("openai");

    const { client } = setupServerClient(session);
    const result = await client.getCurrentSettings();
    expect(result.defaultProvider).toBe("openai");
  });

  it("maps getDefaultThinkingLevel() to defaultThinkingLevel field", async () => {
    const session = makeFakeSession();
    (session.settingsManager.getDefaultThinkingLevel as ReturnType<typeof vi.fn>).mockReturnValue("high");

    const { client } = setupServerClient(session);
    const result = await client.getCurrentSettings();
    expect(result.defaultThinkingLevel).toBe("high");
  });

  it("maps getCompactionEnabled() to autoCompaction field (not autoRetry)", async () => {
    const session = makeFakeSession();
    (session.settingsManager.getCompactionEnabled as ReturnType<typeof vi.fn>).mockReturnValue(false);
    (session.settingsManager.getRetryEnabled as ReturnType<typeof vi.fn>).mockReturnValue(true);

    const { client } = setupServerClient(session);
    const result = await client.getCurrentSettings();
    // Explicit cross-check: compaction and retry must not be swapped.
    expect(result.autoCompaction).toBe(false);
    expect(result.autoRetry).toBe(true);
  });

  it("maps getRetryEnabled() to autoRetry field (not autoCompaction)", async () => {
    const session = makeFakeSession();
    (session.settingsManager.getCompactionEnabled as ReturnType<typeof vi.fn>).mockReturnValue(true);
    (session.settingsManager.getRetryEnabled as ReturnType<typeof vi.fn>).mockReturnValue(false);

    const { client } = setupServerClient(session);
    const result = await client.getCurrentSettings();
    expect(result.autoCompaction).toBe(true);
    expect(result.autoRetry).toBe(false);
  });

  it("result does not contain unexpected upstream fields", async () => {
    const session = makeFakeSession();
    const { client } = setupServerClient(session);

    const result = await client.getCurrentSettings() as Record<string, unknown>;

    // The handler must not pass through any other SettingsManager properties.
    const allowedKeys = new Set<string>(
      [
        "defaultModel",
        "defaultProvider",
        "defaultThinkingLevel",
        "autoCompaction",
        "autoRetry",
        "preferHardwareAcceleratedModels",
      ],
    );
    for (const key of Object.keys(result)) {
      expect(allowedKeys.has(key), `unexpected field on wire: ${key}`).toBe(true);
    }
  });

  it("wire type is assignable to CurrentSettingsResult without type errors", async () => {
    const session = makeFakeSession();
    const { client } = setupServerClient(session);

    // TypeScript will catch a shape mismatch at compile time via the typed helper.
    const result: CurrentSettingsResult = await client.getCurrentSettings();
    expect(result).toBeDefined();
  });
});

// ---------------------------------------------------------------------------
// B. translateAssistantMessageEvent → MessageDelta wire shapes
// ---------------------------------------------------------------------------

/**
 * Route a simulated upstream AssistantMessageEvent through the session-event
 * subscriber and collect the resulting message_update delta from the wire.
 *
 * The subscriber flow is:
 *   upstream emits message_start (role=assistant)
 *   then emits message_update { assistantMessageEvent: evt }
 *
 * The server allocates a messageId and passes the translated delta on the wire.
 */
async function translateViaServer(
  upstreamAssistantEvt: unknown,
): Promise<MessageDelta | null> {
  const session = makeFakeSession();
  const { receivedEvents, sessionEventHandler } = setupServerClient(session);

  // First emit message_start so the server tracks a currentAssistantMsgId.
  sessionEventHandler({ type: "message_start", message: { role: "assistant" } });
  await flushMicrotasks();

  // Now emit the message_update carrying the upstream AssistantMessageEvent.
  sessionEventHandler({ type: "message_update", assistantMessageEvent: upstreamAssistantEvt });
  await flushMicrotasks();

  const update = receivedEvents.find(
    (e) => e.type === "message_update",
  ) as Extract<PiRpcEvent, { type: "message_update" }> | undefined;

  return update?.delta ?? null;
}

describe("translateAssistantMessageEvent — MessageDelta wire shapes", () => {
  beforeEach(() => { entryIdCounter = 0; });

  it("text_start: wire has type=text_start and contentIndex", async () => {
    const delta = await translateViaServer({ type: "text_start", contentIndex: 0 });
    expect(delta).not.toBeNull();
    expect(delta!.type).toBe("text_start");
    expect(typeof (delta as Extract<MessageDelta, { type: "text_start" }>).contentIndex).toBe("number");
  });

  it("text_delta: wire has type=text_delta, contentIndex, and delta string", async () => {
    const delta = await translateViaServer({ type: "text_delta", contentIndex: 0, delta: "hello " });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "text_delta" }>;
    expect(typed.type).toBe("text_delta");
    expect(typeof typed.contentIndex).toBe("number");
    expect(typed.delta).toBe("hello ");
  });

  it("text_end: wire has type=text_end, contentIndex, and content string", async () => {
    const delta = await translateViaServer({ type: "text_end", contentIndex: 0, content: "hello world" });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "text_end" }>;
    expect(typed.type).toBe("text_end");
    expect(typed.content).toBe("hello world");
  });

  it("thinking_start: wire has type=thinking_start and contentIndex", async () => {
    const delta = await translateViaServer({ type: "thinking_start", contentIndex: 1 });
    expect(delta).not.toBeNull();
    expect(delta!.type).toBe("thinking_start");
  });

  it("thinking_delta: wire has type=thinking_delta, contentIndex, and delta string", async () => {
    const delta = await translateViaServer({ type: "thinking_delta", contentIndex: 1, delta: "I think" });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "thinking_delta" }>;
    expect(typed.type).toBe("thinking_delta");
    expect(typed.delta).toBe("I think");
  });

  it("thinking_end: wire has type=thinking_end, contentIndex, and content string", async () => {
    const delta = await translateViaServer({ type: "thinking_end", contentIndex: 1, content: "I think therefore I am" });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "thinking_end" }>;
    expect(typed.type).toBe("thinking_end");
    expect(typed.content).toBe("I think therefore I am");
  });

  it("toolcall_start: wire has type=toolcall_start and contentIndex", async () => {
    const delta = await translateViaServer({ type: "toolcall_start", contentIndex: 2 });
    expect(delta).not.toBeNull();
    expect(delta!.type).toBe("toolcall_start");
    expect(typeof (delta as Extract<MessageDelta, { type: "toolcall_start" }>).contentIndex).toBe("number");
  });

  /**
   * CRITICAL: upstream emits "toolcall_delta", but the PiDroid wire type is
   * "toolcall_input_delta". The handler renames it. This is the rename that
   * TypeScript cannot catch across the cast.
   */
  it("toolcall_delta → toolcall_input_delta: wire type is toolcall_input_delta (NOT toolcall_delta)", async () => {
    const delta = await translateViaServer({ type: "toolcall_delta", contentIndex: 2, delta: '{"path":' });
    expect(delta).not.toBeNull();
    // Wire type MUST be toolcall_input_delta — the upstream name "toolcall_delta" must not leak.
    expect(delta!.type).toBe("toolcall_input_delta");
    expect(delta!.type).not.toBe("toolcall_delta");
    const typed = delta as Extract<MessageDelta, { type: "toolcall_input_delta" }>;
    expect(typed.delta).toBe('{"path":');
    expect(typeof typed.contentIndex).toBe("number");
  });

  /**
   * toolcall_end extracts id and name from a nested toolCall object, not from
   * top-level fields. If the field extraction changes, toolCallId/toolName are
   * lost from the wire.
   */
  it("toolcall_end: wire has type=toolcall_end, toolCallId from toolCall.id, and toolName from toolCall.name", async () => {
    const delta = await translateViaServer({
      type: "toolcall_end",
      contentIndex: 2,
      toolCall: { id: "tc-abc-123", name: "write_file" },
    });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "toolcall_end" }>;
    expect(typed.type).toBe("toolcall_end");
    expect(typed.toolCallId).toBe("tc-abc-123");
    expect(typed.toolName).toBe("write_file");
    expect(typeof typed.contentIndex).toBe("number");
  });

  it("done: wire has type=done and reason", async () => {
    const delta = await translateViaServer({ type: "done", reason: "stop" });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "done" }>;
    expect(typed.type).toBe("done");
    expect(typed.reason).toBe("stop");
  });

  it("error: wire has type=error, reason, and message (from errorMessage or reason)", async () => {
    const delta = await translateViaServer({
      type: "error",
      reason: "error",
      error: { errorMessage: "API rate limit exceeded" },
    });
    expect(delta).not.toBeNull();
    const typed = delta as Extract<MessageDelta, { type: "error" }>;
    expect(typed.type).toBe("error");
    expect(typed.reason).toBe("error");
    expect(typed.message).toBe("API rate limit exceeded");
  });

  it("unknown upstream type returns null (no delta emitted)", async () => {
    // A future upstream event type we haven't handled should be silently dropped.
    const delta = await translateViaServer({ type: "some_future_event", contentIndex: 0 });
    expect(delta).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// C. handleSessionEvent — message lifecycle wire shapes
// ---------------------------------------------------------------------------

describe("handleSessionEvent — message lifecycle wire shapes", () => {
  beforeEach(() => { entryIdCounter = 0; });

  it("agent_start: wire event has type=agent_start and no extra required fields", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "agent_start" });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "agent_start");
    expect(ev).toBeDefined();
    expect(ev!.type).toBe("agent_start");
  });

  it("agent_end: wire event has type, messageCount (number), and willRetry (boolean)", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    // Upstream agent_end carries messages array + willRetry flag.
    sessionEventHandler({
      type: "agent_end",
      messages: [{ role: "assistant" }, { role: "user" }],
      willRetry: false,
    });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "agent_end") as
      | Extract<PiRpcEvent, { type: "agent_end" }>
      | undefined;
    expect(ev).toBeDefined();
    expect(typeof ev!.messageCount).toBe("number");
    expect(ev!.messageCount).toBe(2);
    expect(typeof ev!.willRetry).toBe("boolean");
  });

  it("agent_end: messageCount is 0 when upstream messages is absent", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    // Simulate upstream that doesn't include messages (optional/undefined).
    sessionEventHandler({ type: "agent_end" });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "agent_end") as
      | Extract<PiRpcEvent, { type: "agent_end" }>
      | undefined;
    expect(ev).toBeDefined();
    expect(ev!.messageCount).toBe(0);
  });

  it("message_start: wire event has type, messageId (string), and role=assistant", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "message_start", message: { role: "assistant" } });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "message_start") as
      | Extract<PiRpcEvent, { type: "message_start" }>
      | undefined;
    expect(ev).toBeDefined();
    expect(typeof ev!.messageId).toBe("string");
    expect(ev!.messageId.length).toBeGreaterThan(0);
    expect(ev!.role).toBe("assistant");
  });

  it("message_start: non-assistant role does not emit a message_start event", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "message_start", message: { role: "user" } });
    await flushMicrotasks();

    const ev = receivedEvents.find((e) => e.type === "message_start");
    expect(ev).toBeUndefined();
  });

  it("message_end: wire event has type and messageId matching the prior message_start", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "message_start", message: { role: "assistant" } });
    await flushMicrotasks();

    const startEv = receivedEvents.find((e) => e.type === "message_start") as
      | Extract<PiRpcEvent, { type: "message_start" }>
      | undefined;
    expect(startEv).toBeDefined();

    sessionEventHandler({ type: "message_end" });
    await flushMicrotasks();

    const endEv = receivedEvents.find((e) => e.type === "message_end") as
      | Extract<PiRpcEvent, { type: "message_end" }>
      | undefined;
    expect(endEv).toBeDefined();
    expect(typeof endEv!.messageId).toBe("string");
    // The messageId in message_end must match the one from message_start.
    expect(endEv!.messageId).toBe(startEv!.messageId);
  });

  it("message_end: an error-terminated turn emits an error message_update so the UI isn't a silent empty bubble", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "message_start", message: { role: "assistant" } });
    await flushMicrotasks();

    // pi-agent-core emits ONLY message_end (no message_update) for a terminal
    // error; the final assistant message carries stopReason:"error" +
    // errorMessage. Without surfacing it here the UI shows nothing.
    sessionEventHandler({
      type: "message_end",
      message: {
        role: "assistant",
        stopReason: "error",
        errorMessage: "Input token ids are too long. Exceeding the maximum number of tokens allowed: 2681 >= 2048",
        content: [],
      },
    });
    await flushMicrotasks();

    const errUpdate = receivedEvents.find(
      (e) => e.type === "message_update" && (e as { delta?: { type?: string } }).delta?.type === "error",
    ) as Extract<PiRpcEvent, { type: "message_update" }> | undefined;
    expect(errUpdate, "expected an error message_update before message_end").toBeDefined();
    const delta = errUpdate!.delta as { type: "error"; reason: string; message: string };
    expect(delta.reason).toBe("error");
    expect(delta.message).toContain("too long");
    // The message_end must still fire (turn completes), after the error update.
    expect(receivedEvents.find((e) => e.type === "message_end")).toBeDefined();
  });

  it("message_end: a normal (non-error) turn emits NO error message_update", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "message_start", message: { role: "assistant" } });
    await flushMicrotasks();
    sessionEventHandler({ type: "message_end", message: { role: "assistant", stopReason: "stop", content: [] } });
    await flushMicrotasks();

    const errUpdate = receivedEvents.find(
      (e) => e.type === "message_update" && (e as { delta?: { type?: string } }).delta?.type === "error",
    );
    expect(errUpdate, "a successful turn must not synthesize an error").toBeUndefined();
  });

  it("message_update: wire event carries delta translated via translateAssistantMessageEvent", async () => {
    const session = makeFakeSession();
    const { receivedEvents, sessionEventHandler } = setupServerClient(session);

    sessionEventHandler({ type: "message_start", message: { role: "assistant" } });
    await flushMicrotasks();

    sessionEventHandler({
      type: "message_update",
      assistantMessageEvent: { type: "text_delta", contentIndex: 0, delta: "hi there" },
    });
    await flushMicrotasks();

    const updateEv = receivedEvents.find((e) => e.type === "message_update") as
      | Extract<PiRpcEvent, { type: "message_update" }>
      | undefined;
    expect(updateEv).toBeDefined();
    expect(typeof updateEv!.messageId).toBe("string");
    expect(updateEv!.delta).toBeDefined();
    expect(updateEv!.delta.type).toBe("text_delta");
    const deltaTyped = updateEv!.delta as Extract<MessageDelta, { type: "text_delta" }>;
    expect(deltaTyped.delta).toBe("hi there");
  });
});

// ---------------------------------------------------------------------------
// D. custom_entry_appended wire shape
// ---------------------------------------------------------------------------

describe("custom_entry_appended — wire shape contract", () => {
  beforeEach(() => { entryIdCounter = 0; });

  it("emits event with all required fields: type, entryId, customType, data", async () => {
    const session = makeFakeSession();
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => receivedEvents.push(ev));
    await flushMicrotasks();

    // Simulate an extension calling pi.appendEntry("status", { count: 7 }).
    // The interceptor patch on the real sessionManager forwards the call.
    session.sessionManager.appendCustomEntry("status_widget", { count: 7 });
    await flushMicrotasks();

    const appended = receivedEvents.find((e) => e.type === "custom_entry_appended") as
      | Extract<PiRpcEvent, { type: "custom_entry_appended" }>
      | undefined;
    expect(appended).toBeDefined();
    expect(appended!.type).toBe("custom_entry_appended");
    expect(typeof appended!.entryId).toBe("string");
    expect(appended!.entryId.length).toBeGreaterThan(0);
    expect(appended!.customType).toBe("status_widget");
    expect(appended!.data).toEqual({ count: 7 });
  });

  it("data field is null (not undefined) when appendCustomEntry is called without data", async () => {
    const session = makeFakeSession();
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => receivedEvents.push(ev));
    await flushMicrotasks();

    session.sessionManager.appendCustomEntry("ping");
    await flushMicrotasks();

    const appended = receivedEvents.find((e) => e.type === "custom_entry_appended") as
      | Extract<PiRpcEvent, { type: "custom_entry_appended" }>
      | undefined;
    expect(appended).toBeDefined();
    // Wire declares data: unknown — the server sends null (not undefined) for absent data.
    expect(appended!.data).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// E. custom_message_appended wire shape
// ---------------------------------------------------------------------------

describe("custom_message_appended — wire shape contract", () => {
  beforeEach(() => { entryIdCounter = 0; });

  it("emits event with all required fields: type, entryId, customType, content, display, details", async () => {
    const session = makeFakeSession();
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => receivedEvents.push(ev));
    await flushMicrotasks();

    // Simulate ctx.ui.sendMessage() calling appendCustomMessageEntry.
    session.sessionManager.appendCustomMessageEntry("user_message", "Hello from extension", true, { source: "test" });
    await flushMicrotasks();

    const appended = receivedEvents.find((e) => e.type === "custom_message_appended") as
      | Extract<PiRpcEvent, { type: "custom_message_appended" }>
      | undefined;
    expect(appended).toBeDefined();
    expect(appended!.type).toBe("custom_message_appended");
    expect(typeof appended!.entryId).toBe("string");
    expect(appended!.entryId.length).toBeGreaterThan(0);
    expect(appended!.customType).toBe("user_message");
    expect(appended!.content).toBe("Hello from extension");
    expect(appended!.display).toBe(true);
    expect(appended!.details).toEqual({ source: "test" });
  });

  it("display=false is preserved on the wire (LLM-context-only messages)", async () => {
    const session = makeFakeSession();
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => receivedEvents.push(ev));
    await flushMicrotasks();

    session.sessionManager.appendCustomMessageEntry("context_inject", "system context", false);
    await flushMicrotasks();

    const appended = receivedEvents.find((e) => e.type === "custom_message_appended") as
      | Extract<PiRpcEvent, { type: "custom_message_appended" }>
      | undefined;
    expect(appended).toBeDefined();
    expect(appended!.display).toBe(false);
  });

  it("details field is null (not undefined) when called without details", async () => {
    const session = makeFakeSession();
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => receivedEvents.push(ev));
    await flushMicrotasks();

    session.sessionManager.appendCustomMessageEntry("simple", "hello", true);
    await flushMicrotasks();

    const appended = receivedEvents.find((e) => e.type === "custom_message_appended") as
      | Extract<PiRpcEvent, { type: "custom_message_appended" }>
      | undefined;
    expect(appended).toBeDefined();
    // Wire declares details: unknown — server sends null (not undefined) for absent details.
    expect(appended!.details).toBeNull();
  });

  it("content can be an array (multi-part content)", async () => {
    const session = makeFakeSession();
    const { port1, port2 } = createInMemoryChannel();
    const runtime = makeFakeRuntime(session);

    const receivedEvents: PiRpcEvent[] = [];
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);
    client.subscribe((ev) => receivedEvents.push(ev));
    await flushMicrotasks();

    const contentParts = [{ type: "text", text: "Hello" }, { type: "text", text: "World" }];
    session.sessionManager.appendCustomMessageEntry("multi_part", contentParts, true);
    await flushMicrotasks();

    const appended = receivedEvents.find((e) => e.type === "custom_message_appended") as
      | Extract<PiRpcEvent, { type: "custom_message_appended" }>
      | undefined;
    expect(appended).toBeDefined();
    expect(Array.isArray(appended!.content)).toBe(true);
    expect(appended!.content).toEqual(contentParts);
  });
});
