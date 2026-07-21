/**
 * Task 13: `get_entries` / `get_tree` RPC read-plumbing (no branch UI).
 *
 * Verifies that the get_entries and get_tree handlers call through to
 * SessionManager.getEntries()/getTree()/getLeafId() and return the results
 * on the wire, round-tripped through the RPC dispatch harness and the typed
 * PiRpcClient methods. Not a tautology: assertions check specific field
 * values (entry ids, tree shape, leafId) that only pass if the handler
 * actually forwards the fake session's data rather than returning a stub.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { SessionEntry, SessionTreeNode } from "../src/pi-rpc/types";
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

const FAKE_ENTRIES: SessionEntry[] = [
  {
    type: "message",
    id: "entry-1",
    parentId: null,
    timestamp: "2026-07-20T00:00:00.000Z",
    message: { role: "user", content: "hello" },
  } as unknown as SessionEntry,
  {
    type: "message",
    id: "entry-2",
    parentId: "entry-1",
    timestamp: "2026-07-20T00:00:01.000Z",
    message: { role: "assistant", content: [{ type: "text", text: "hi" }] },
  } as unknown as SessionEntry,
];

const FAKE_TREE: SessionTreeNode[] = [
  {
    entry: FAKE_ENTRIES[0]!,
    children: [
      {
        entry: FAKE_ENTRIES[1]!,
        children: [],
      },
    ],
  },
];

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
      getLeafId: vi.fn().mockReturnValue("entry-2"),
      getSessionDir: vi.fn().mockReturnValue("/sessions"),
      getEntries: vi.fn().mockReturnValue(FAKE_ENTRIES),
      getTree: vi.fn().mockReturnValue(FAKE_TREE),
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
    getSessionStats: vi.fn().mockReturnValue({
      sessionFile: "/sessions/test.jsonl",
      sessionId: "sess-001",
      tokens: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
      cost: 0,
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

describe("get_entries / get_tree — read plumbing", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("get_entries returns the session's entries and leafId, round-tripped from the fake session", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.getEntries();

    expect(session.sessionManager.getEntries).toHaveBeenCalled();
    expect(result.entries).toHaveLength(2);
    expect(result.entries.map((e: SessionEntry) => e.id)).toEqual(["entry-1", "entry-2"]);
    expect(result.leafId).toBe("entry-2");
  });

  it("get_entries slices to entries after `since` when provided", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.getEntries("entry-1");

    expect(result.entries.map((e: SessionEntry) => e.id)).toEqual(["entry-2"]);
  });

  it("get_entries errors when `since` does not match any entry", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await expect(client.getEntries("does-not-exist")).rejects.toThrow(/does-not-exist/);
  });

  it("get_tree returns the session's tree and leafId, round-tripped from the fake session", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.getTree();

    expect(session.sessionManager.getTree).toHaveBeenCalled();
    expect(result.tree).toHaveLength(1);
    expect(result.tree[0]!.entry.id).toBe("entry-1");
    expect(result.tree[0]!.children[0]!.entry.id).toBe("entry-2");
    expect(result.leafId).toBe("entry-2");
  });
});
