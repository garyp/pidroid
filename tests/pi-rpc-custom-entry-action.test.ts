/**
 * Wire-shape test for the custom_entry_action Pi RPC command.
 * This is a typed main→worker fire-and-forget command — the server
 * dispatches it to extension-host's dispatcher map and does not reply.
 */
import { describe, expect, it } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";

describe("PiRpcCommand: custom_entry_action", () => {
  it("accepts a structurally valid custom_entry_action command", () => {
    const cmd: PiRpcCommand = {
      id: "cmd-1",
      type: "custom_entry_action",
      entryId: "entry-42",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    };
    expect(cmd.type).toBe("custom_entry_action");
    expect(cmd.extensionName).toBe("sample-checklist");
  });

  it("survives structured clone (postMessage compatibility)", () => {
    const cmd: PiRpcCommand = {
      id: "cmd-2",
      type: "custom_entry_action",
      entryId: "entry-7",
      extensionName: "todo",
      handlerSubKey: "groceries",
      action: "toggle",
      payload: { itemId: "x-1" },
    };
    const cloned = structuredClone(cmd);
    expect(cloned).toEqual(cmd);
  });
});

import { vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { wrapPiForExtension, _resetForTests } from "../src/agent/extension-host";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

// node-fs stub mock — required because pi-rpc-server transitively pulls in
// the node-fs stub at module-load time for its OPFS interactions.
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

function flushMicrotasks(): Promise<void> {
  return new Promise<void>((resolve) => queueMicrotask(resolve));
}

function makeFakeSessionManager() {
  return {
    getLeafId: vi.fn().mockReturnValue("leaf-1"),
    getSessionDir: vi.fn().mockReturnValue("/sessions"),
    appendCustomEntry: vi.fn().mockImplementation((_customType: string, _data?: unknown) => "entry-x"),
  } as any;
}

function makeFakeSession() {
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
  } as any;
}

function makeFakeRuntime(session: any) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

describe("pi-rpc-server: custom_entry_action dispatch", () => {
  beforeEach(() => {
    _resetForTests();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  it("dispatches a custom_entry_action command to the registered handler", async () => {
    const { port1: serverPort, port2: clientPort } = createInMemoryChannel();

    const session = makeFakeSession();
    const runtime = makeFakeRuntime(session);

    createPiRpcServer({ port: serverPort, runtime });
    await flushMicrotasks();

    // Register a handler via the wrapper so the dispatcher map is populated.
    const fakeRawPi = {
      appendEntry: vi.fn(),
      sendMessage: vi.fn(),
      registerMessageRenderer: vi.fn(),
      on: vi.fn(),
      registerTool: vi.fn(),
      registerCommand: vi.fn(),
    } as any;
    const pi = wrapPiForExtension("sample-checklist", fakeRawPi);
    const handler = vi.fn();
    (pi as unknown as { onCustomEntryAction: (h: typeof handler) => void }).onCustomEntryAction(handler);

    // Simulate the client sending a custom_entry_action.
    clientPort.postMessage({
      id: "cmd-1",
      type: "custom_entry_action",
      entryId: "entry-42",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });

    await flushMicrotasks();

    expect(handler).toHaveBeenCalledWith({
      subKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-42",
    });
  });
});
