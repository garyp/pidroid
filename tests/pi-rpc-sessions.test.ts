/**
 * Phase 4a integration tests for session lifecycle commands:
 * new_session, list_sessions, delete_session, set_session_name.
 *
 * Uses a minimal fake runtime and session so we don't need a real OPFS
 * environment.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent, PiRpcResponse } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";
import type { LocalModelControl } from "../src/agent/local-model-control";

/** A fully-mocked LocalModelControl (vi.fn per method) for asserting the RPC
 * server routes local-model commands to the injected contract. */
function makeMockLocalModelControl(overrides: Partial<LocalModelControl> = {}) {
  return {
    setConstrainedDecoding: vi.fn(),
    setSpeculativeDecoding: vi.fn(),
    resetLoad: vi.fn(),
    loadEntry: vi.fn(async () => ({ ok: false as const, error: "not configured in test" })),
    ...overrides,
  };
}

// ---------------------------------------------------------------------------
// node-fs stub mock — unlinkSync needs to be a no-op in Node/vitest
// ---------------------------------------------------------------------------
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  // readFileSync returns a Buffer-like Uint8Array by default (no encoding arg)
  readFileSync: vi.fn().mockReturnValue(new Uint8Array([72, 101, 108, 108, 111])), // "Hello"
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

// ---------------------------------------------------------------------------
// @tauri-apps/api/core mock — invoke needs to be mockable per test
// ---------------------------------------------------------------------------
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

// ---------------------------------------------------------------------------
// Helpers: fake session + runtime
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
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({ sessionId: "sess-001", totalMessages: 0 }),
    exportToJsonl: vi.fn().mockReturnValue("/sessions/export.jsonl"),
    exportToHtml: vi.fn().mockResolvedValue("/sessions/export.html"),
    modelRegistry: {
      getAvailable: vi.fn().mockReturnValue([]),
    },
    extensionRunner: {
      onError: vi.fn().mockReturnValue(() => {}),
    },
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
    // Expose a test helper to trigger rebind
    _triggerRebind: async (newSession: unknown) => {
      if (rebindCallback) await rebindCallback(newSession);
    },
  } as any;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("pi-rpc-server (session lifecycle)", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("new_session triggers session_switched event on the Pi RPC channel via the rebind callback", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const newSession = makeFakeSession({
      sessionFile: "/sessions/new.jsonl",
      sessionId: "sess-002",
    });

    // When new_session is called, the runtime fires the rebind callback with newSession.
    runtime.newSession = vi.fn().mockImplementation(async () => {
      await runtime._triggerRebind(newSession);
      return { cancelled: false };
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);

    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    // Send new_session — use sendWithResult() because the command returns a result payload.
    await client.sendWithResult({ type: "new_session" } as any);

    // session_switched should have been emitted during the rebind.
    // Use filter+at(-1): the boot emit (sess-001) fires first; we want the last (post-action) emit.
    const switched = events.filter((e) => e.type === "session_switched").at(-1) as any;
    expect(switched).toBeDefined();
    expect(switched.sessionId).toBe("sess-002");
    expect(switched.sessionPath).toBe("/sessions/new.jsonl");
    expect(switched.cwd).toBe("/project");
  });

  it("list_sessions returns a result via sendWithResult", async () => {
    const { port1, port2 } = createInMemoryChannel();

    // Mock SessionManager.list to avoid a real filesystem call
    const { SessionManager } = await import("@earendil-works/pi-coding-agent");
    const listSpy = vi.spyOn(SessionManager, "list").mockResolvedValue([
      { path: "/sessions/a.jsonl", id: "a", cwd: "/project" } as any,
    ]);

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.listSessions<{ path: string; id: string }[]>();
    expect(result).toHaveLength(1);
    expect(result[0]!.id).toBe("a");

    listSpy.mockRestore();
  });

  it("delete_session surfaces an error cleanly when unlinkSync throws", async () => {
    const { port1, port2 } = createInMemoryChannel();

    // Make unlinkSync throw
    const nodeFs = await import("../src/stubs/node-fs");
    vi.mocked(nodeFs.unlinkSync).mockImplementation(() => {
      throw new Error("ENOENT: no such file");
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const received: PiRpcResponse[] = [];
    port1.onmessage = ({ data }) => received.push(data as PiRpcResponse);

    port1.postMessage({ id: "cmd-del-1", type: "delete_session", sessionPath: "/sessions/gone.jsonl" });

    // Wait for the response
    await new Promise<void>((resolve) => {
      const interval = setInterval(() => {
        if (received.length > 0) { clearInterval(interval); resolve(); }
      }, 10);
    });

    const resp = received.find((r) => r.id === "cmd-del-1");
    expect(resp).toBeDefined();
    expect(resp!.success).toBe(false);
    expect(resp!.error).toMatch(/ENOENT/);
  });

  it("delete_session succeeds (acks) when unlinkSync does not throw", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const nodeFs = await import("../src/stubs/node-fs");
    vi.mocked(nodeFs.unlinkSync).mockImplementation(() => undefined);

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await expect(
      client.send({ type: "delete_session", sessionPath: "/sessions/old.jsonl" } as any),
    ).resolves.toBeUndefined();
  });

  it("set_session_name calls session.setSessionName", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setSessionName("My Session");
    expect(session.setSessionName).toHaveBeenCalledWith("My Session");
  });

  it("dispose clears the rebind callback", async () => {
    const { port1: _p1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    server.dispose();
    // setRebindSession should have been called with undefined on dispose
    expect(runtime.setRebindSession).toHaveBeenLastCalledWith(undefined);
  });

  it("rebind path emits session_switched with the new session's data", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const newSession = makeFakeSession({
      sessionFile: "/sessions/rebind.jsonl",
      sessionId: "sess-rebind-1",
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    // Trigger the rebind callback directly (as the runtime would)
    await runtime._triggerRebind(newSession);

    // Use filter+at(-1): the boot emit (sess-001) fires first; we want the last (post-rebind) emit.
    const switched = events.filter((e) => e.type === "session_switched").at(-1) as any;
    expect(switched).toBeDefined();
    expect(switched.sessionId).toBe("sess-rebind-1");
    expect(switched.sessionPath).toBe("/sessions/rebind.jsonl");
    expect(switched.cwd).toBe("/project");
  });

  it("session_switched carries the pre-existing name of a session loaded via rebind", async () => {
    // Regression test: switching into a session that was already named (e.g.
    // renamed in a prior visit) must surface that name immediately via
    // session_switched, not rely on session_info_changed — upstream only
    // fires that event when a name is *set*, not when a named session is
    // loaded/switched into. Without this, the Chat header shows "(untitled)"
    // for a session that clearly has a title in the Sessions list.
    const { port1, port2 } = createInMemoryChannel();

    const namedSession = makeFakeSession({
      sessionFile: "/sessions/named.jsonl",
      sessionId: "sess-named-1",
      sessionName: "My Renamed Session",
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    await runtime._triggerRebind(namedSession);

    const switched = events.filter((e) => e.type === "session_switched").at(-1) as any;
    expect(switched).toBeDefined();
    expect(switched.name).toBe("My Renamed Session");
    expect(client.getLastSessionName()).toBe("My Renamed Session");
  });

  it("translates compaction_start and compaction_end events to Pi RPC events", async () => {
    const { port1, port2 } = createInMemoryChannel();

    // Capture the subscriber installed by the server
    let sessionSubscriber: ((event: unknown) => void) | undefined;
    session.subscribe = vi.fn((cb) => {
      sessionSubscriber = cb;
      return () => {};
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    // Drive compaction_start
    sessionSubscriber!({ type: "compaction_start", reason: "threshold" });
    // Drive compaction_end with a result
    sessionSubscriber!({
      type: "compaction_end",
      reason: "threshold",
      aborted: false,
      willRetry: false,
      result: { summary: "done", firstKeptEntryId: "e1", tokensBefore: 1000 },
    });

    // Give microtasks a chance to flush
    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const start = events.find((e) => e.type === "compaction_start") as any;
    expect(start).toBeDefined();
    expect(start.reason).toBe("threshold");

    const end = events.find((e) => e.type === "compaction_end") as any;
    expect(end).toBeDefined();
    expect(end.reason).toBe("threshold");
    expect(end.aborted).toBe(false);
    expect(end.result?.summary).toBe("done");
  });

  it("propagates estimatedTokensAfter, reason, and willRetry on compaction_end (Task 9)", async () => {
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

    // Fixture shaped exactly like the real upstream AgentSessionEvent
    // (agent-session.d.ts "compaction_end" + CompactionResult from
    // core/compaction/compaction.d.ts): reason/willRetry are top-level on
    // the event, estimatedTokensAfter lives on the nested CompactionResult.
    sessionSubscriber!({ type: "compaction_start", reason: "overflow" });
    sessionSubscriber!({
      type: "compaction_end",
      reason: "overflow",
      aborted: false,
      willRetry: true,
      result: {
        summary: "Summarized the earlier turns.",
        firstKeptEntryId: "entry-42",
        tokensBefore: 5000,
        estimatedTokensAfter: 1200,
      },
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const start = events.find((e) => e.type === "compaction_start") as any;
    expect(start.reason).toBe("overflow");

    const end = events.find((e) => e.type === "compaction_end") as any;
    expect(end).toBeDefined();
    expect(end.reason).toBe("overflow");
    expect(end.willRetry).toBe(true);
    expect(end.estimatedTokensAfter).toBe(1200);
    expect(end.result?.estimatedTokensAfter).toBe(1200);
  });

  it("forwards extension_error events when the runner emits them", async () => {
    const { port1, port2 } = createInMemoryChannel();

    // Capture the onError callback installed by the server
    let onErrorCallback: ((error: unknown) => void) | undefined;
    session.extensionRunner = {
      onError: vi.fn((cb) => {
        onErrorCallback = cb;
        return () => {};
      }),
    };

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    client.subscribe((e) => events.push(e));

    // Trigger an extension error
    onErrorCallback!({
      extensionPath: "/extensions/my-ext",
      error: "Something went wrong",
    });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const err = events.find((e) => e.type === "extension_error") as any;
    expect(err).toBeDefined();
    expect(err.source).toBe("/extensions/my-ext");
    expect(err.message).toBe("Something went wrong");
  });

  it("translates session_info_changed events", async () => {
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

    sessionSubscriber!({ type: "session_info_changed", name: "renamed" });

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const evt = events.find((e) => e.type === "session_info_changed") as any;
    expect(evt).toBeDefined();
    expect(evt.name).toBe("renamed");
  });

  it("delete_session switches to a new session first, then deletes the file, when deleting the active session", async () => {
    const { port1, port2 } = createInMemoryChannel();

    // session.sessionFile is "/sessions/test.jsonl" from makeFakeSession
    const newSession = makeFakeSession({
      sessionFile: "/sessions/new.jsonl",
      sessionId: "sess-002",
    });
    runtime.newSession = vi.fn().mockImplementation(async () => {
      await runtime._triggerRebind(newSession);
      return { cancelled: false };
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const nodeFs = await import("../src/stubs/node-fs");
    const unlinkMock = vi.mocked(nodeFs.unlinkSync);
    unlinkMock.mockClear();

    const received: PiRpcResponse[] = [];
    port1.onmessage = ({ data }) => received.push(data as PiRpcResponse);

    port1.postMessage({
      id: "cmd-del-active",
      type: "delete_session",
      sessionPath: "/sessions/test.jsonl",
    });

    await new Promise<void>((resolve) => {
      const interval = setInterval(() => {
        if (received.length > 0) { clearInterval(interval); resolve(); }
      }, 10);
    });

    const resp = received.find((r) => r.id === "cmd-del-active");
    expect(resp).toBeDefined();
    expect(resp!.success).toBe(true);
    expect(runtime.newSession).toHaveBeenCalled();
    expect(unlinkMock).toHaveBeenCalledWith("/sessions/test.jsonl");
  });

  it("delete_session leaves the file in place when the active-session switch is cancelled", async () => {
    const { port1, port2 } = createInMemoryChannel();

    runtime.newSession = vi.fn().mockResolvedValue({ cancelled: true });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const nodeFs = await import("../src/stubs/node-fs");
    const unlinkMock = vi.mocked(nodeFs.unlinkSync);
    unlinkMock.mockClear();

    const received: PiRpcResponse[] = [];
    port1.onmessage = ({ data }) => received.push(data as PiRpcResponse);

    port1.postMessage({
      id: "cmd-del-active-cancelled",
      type: "delete_session",
      sessionPath: "/sessions/test.jsonl",
    });

    await new Promise<void>((resolve) => {
      const interval = setInterval(() => {
        if (received.length > 0) { clearInterval(interval); resolve(); }
      }, 10);
    });

    const resp = received.find((r) => r.id === "cmd-del-active-cancelled");
    expect(resp).toBeDefined();
    expect(resp!.success).toBe(false);
    expect(unlinkMock).not.toHaveBeenCalled();
  });

  it("export_session_jsonl writes the file, then shares it by path, returning 'shared' (Android path)", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const { invoke } = await import("@tauri-apps/api/core");
    const mockInvoke = vi.mocked(invoke);
    mockInvoke.mockClear();
    // export_write returns the absolute path it wrote; share_file succeeds,
    // simulating Android.
    const WRITTEN = "/data/user/0/app.pidroid/cache/exports/s-1.jsonl";
    mockInvoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "export_write" ? WRITTEN : undefined),
    );

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.sendWithResult({ type: "export_session_jsonl" } as any);

    // The file must be materialised on disk BEFORE the share: the Android share
    // sheet hands out a FileProvider content:// URI, which needs a real file.
    const writeCall = mockInvoke.mock.calls.find((c) => c[0] === "export_write");
    expect(writeCall).toBeDefined();
    const writeArgs = writeCall![1] as { name: string; contentBase64: string };
    // A bare filename, never a path — the exports dir has no subdirectories and
    // Rust rejects separators.
    expect(writeArgs.name).not.toContain("/");
    expect(writeArgs.contentBase64).toBeTruthy();

    // share_file is handed the path export_write returned — never the file's
    // contents. Passing the JSONL itself as an intent extra is what used to
    // kill the app process.
    const shareCall = mockInvoke.mock.calls.find((c) => c[0] === "share_file");
    expect(shareCall).toBeDefined();
    const shareArgs = shareCall![1] as { path: string; mimeType?: string; text?: string };
    expect(shareArgs.path).toBe(WRITTEN);
    expect(shareArgs.text).toBeUndefined();

    // Ordering matters — a share of a not-yet-written file resolves to nothing.
    const order = mockInvoke.mock.calls.map((c) => c[0]);
    expect(order.indexOf("export_write")).toBeLessThan(order.indexOf("share_file"));

    expect(result).toBe("shared");
  });

  it("export_session_jsonl returns the on-disk path when the share sheet is unavailable", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const { invoke } = await import("@tauri-apps/api/core");
    const mockInvoke = vi.mocked(invoke);
    mockInvoke.mockClear();
    const WRITTEN = "/home/u/.cache/app.pidroid/exports/s-1.jsonl";
    // share_file rejects — simulates non-Android (desktop).
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "share_file") {
        return Promise.reject(new Error("share_file not available on this platform"));
      }
      return Promise.resolve(cmd === "export_write" ? WRITTEN : undefined);
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.sendWithResult({ type: "export_session_jsonl" } as any);

    const writeCall = mockInvoke.mock.calls.find((c) => c[0] === "export_write");
    expect(writeCall).toBeDefined();
    expect((writeCall![1] as { name: string }).name).toMatch(/\.jsonl$/);
    // The user is told where the file actually is, not a name they cannot use.
    expect(result).toBe(WRITTEN);
  });

  it("export_session_jsonl takes only the basename of a caller-supplied outputPath", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const { invoke } = await import("@tauri-apps/api/core");
    const mockInvoke = vi.mocked(invoke);
    mockInvoke.mockClear();
    const WRITTEN = "/home/u/.cache/app.pidroid/exports/custom-name.jsonl";
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "share_file") {
        return Promise.reject(new Error("share_file not available on this platform"));
      }
      return Promise.resolve(cmd === "export_write" ? WRITTEN : undefined);
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.sendWithResult({
      type: "export_session_jsonl",
      outputPath: "exports/custom-name.jsonl",
    } as any);

    // The exports dir is flat and Rust rejects separators, so the directory
    // part of outputPath is dropped here rather than failing the export.
    const writeCall = mockInvoke.mock.calls.find((c) => c[0] === "export_write");
    expect((writeCall![1] as { name: string }).name).toBe("custom-name.jsonl");
    expect(result).toBe(WRITTEN);
  });

  it("export_session_jsonl propagates errors and does not write when the upstream export fails", async () => {
    const { port1, port2 } = createInMemoryChannel();

    const { invoke } = await import("@tauri-apps/api/core");
    const mockInvoke = vi.mocked(invoke);
    mockInvoke.mockClear();
    mockInvoke.mockResolvedValue(undefined);

    // Make the upstream exportToJsonl throw
    session.exportToJsonl = vi.fn().mockImplementation(() => {
      throw new Error("OPFS write failed");
    });

    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });

    const received: PiRpcResponse[] = [];
    port1.onmessage = ({ data }) => received.push(data as PiRpcResponse);

    port1.postMessage({ id: "cmd-export-fail", type: "export_session_jsonl" });

    await new Promise<void>((resolve) => {
      const interval = setInterval(() => {
        if (received.length > 0) { clearInterval(interval); resolve(); }
      }, 10);
    });

    const resp = received.find((r) => r.id === "cmd-export-fail");
    expect(resp).toBeDefined();
    expect(resp!.success).toBe(false);
    expect(resp!.error).toMatch(/OPFS write failed/);

    // export_write must not have been called
    const fsCopyInCall = mockInvoke.mock.calls.find((c) => c[0] === "export_write");
    expect(fsCopyInCall).toBeUndefined();
  });

  // ── fork ──────────────────────────────────────────────────────────────────

  it("fork without position calls runtime.fork(entryId, undefined)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.fork("entry-abc");
    expect(runtime.fork).toHaveBeenCalledWith("entry-abc", undefined);
  });

  it("fork with position='before' calls runtime.fork(entryId, { position: 'before' })", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.fork("entry-abc", "before");
    expect(runtime.fork).toHaveBeenCalledWith("entry-abc", { position: "before" });
  });

  it("fork with position='at' calls runtime.fork(entryId, { position: 'at' })", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.fork("entry-abc", "at");
    expect(runtime.fork).toHaveBeenCalledWith("entry-abc", { position: "at" });
  });

  // ── compact ───────────────────────────────────────────────────────────────

  it("compact without customInstructions calls currentSession.compact(undefined)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.compact();
    expect(session.compact).toHaveBeenCalledWith(undefined);
  });

  it("compact with customInstructions passes the string to currentSession.compact", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.compact("focus on recent changes");
    expect(session.compact).toHaveBeenCalledWith("focus on recent changes");
  });

  // ── set_auto_compaction ───────────────────────────────────────────────────

  it("set_auto_compaction(true) calls currentSession.setAutoCompactionEnabled(true)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setAutoCompaction(true);
    expect(session.setAutoCompactionEnabled).toHaveBeenCalledWith(true);
  });

  it("set_auto_compaction(false) calls currentSession.setAutoCompactionEnabled(false)", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await client.setAutoCompaction(false);
    expect(session.setAutoCompactionEnabled).toHaveBeenCalledWith(false);
  });

  // ── export_html ───────────────────────────────────────────────────────────

  it("export_html calls currentSession.exportToHtml() and returns the resolved path", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.exportHtml();
    expect(session.exportToHtml).toHaveBeenCalledWith(undefined);
    expect(result).toBe("/sessions/export.html");
  });

  it("export_html passes outputPath to currentSession.exportToHtml and returns the resolved path", async () => {
    const { port1, port2 } = createInMemoryChannel();
    session.exportToHtml = vi.fn().mockResolvedValue("exports/custom.html");
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.exportHtml("exports/custom.html");
    expect(session.exportToHtml).toHaveBeenCalledWith("exports/custom.html");
    expect(result).toBe("exports/custom.html");
  });

  // ── get_current_settings ──────────────────────────────────────────────────

  it("get_current_settings returns settings from currentSession.settingsManager", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.getCurrentSettings();
    expect(session.settingsManager.getDefaultModel).toHaveBeenCalled();
    expect(session.settingsManager.getDefaultProvider).toHaveBeenCalled();
    expect(session.settingsManager.getDefaultThinkingLevel).toHaveBeenCalled();
    expect(session.settingsManager.getCompactionEnabled).toHaveBeenCalled();
    expect(session.settingsManager.getRetryEnabled).toHaveBeenCalled();
    expect(result).toEqual({
      defaultModel: "claude-opus",
      defaultProvider: "anthropic",
      defaultThinkingLevel: "medium",
      autoCompaction: true,
      autoRetry: false,
    });
  });

  it("get_current_settings includes autoRetry in result", async () => {
    const { port1, port2 } = createInMemoryChannel();
    session.settingsManager = {
      getDefaultModel: vi.fn().mockReturnValue("claude-opus"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("medium"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(true),
    };
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.getCurrentSettings();
    expect(session.settingsManager.getRetryEnabled).toHaveBeenCalled();
    expect(result.autoRetry).toBe(true);
  });

  it("get_current_settings reflects unset fields when settingsManager returns undefined", async () => {
    const { port1, port2 } = createInMemoryChannel();
    session.settingsManager = {
      getDefaultModel: vi.fn().mockReturnValue(undefined),
      getDefaultProvider: vi.fn().mockReturnValue(undefined),
      getDefaultThinkingLevel: vi.fn().mockReturnValue(undefined),
      getCompactionEnabled: vi.fn().mockReturnValue(undefined),
      getRetryEnabled: vi.fn().mockReturnValue(undefined),
    };
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.getCurrentSettings();
    expect(result).toEqual({
      defaultModel: undefined,
      defaultProvider: undefined,
      defaultThinkingLevel: undefined,
      autoCompaction: undefined,
      autoRetry: undefined,
    });
  });

  // ── preferHardwareAcceleratedModels (global app preference) ────────────────
  // Unlike autoRetry/autoCompaction (AgentSession-scoped, read off
  // currentSession.settingsManager), this setting is persisted via the RPC
  // server's `settingsStorage` option directly — it must round-trip with no
  // dependency on the session's settingsManager at all.

  function makeFakeSettingsStorage() {
    let value = false;
    return {
      getPreferHardwareModels: vi.fn(() => value),
      setPreferHardwareModels: vi.fn((enabled: boolean) => {
        value = enabled;
      }),
    };
  }

  it("persists preferHardwareAcceleratedModels and defaults to false", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const settingsStorage = makeFakeSettingsStorage();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", settingsStorage });
    const client = new PiRpcClient(port1 as any);

    expect((await client.getCurrentSettings()).preferHardwareAcceleratedModels ?? false).toBe(false);

    await client.setPreferHardwareAcceleratedModels(true);

    expect(settingsStorage.setPreferHardwareModels).toHaveBeenCalledWith(true);
    expect((await client.getCurrentSettings()).preferHardwareAcceleratedModels).toBe(true);
  });

  it("set_prefer_hardware_accelerated_models throws when settingsStorage is not configured", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    await expect(client.setPreferHardwareAcceleratedModels(true)).rejects.toThrow(
      /settingsStorage not configured/,
    );
  });

  // Task 7 (per-SoC model selection): the toggle's redownload flow issues a
  // cross-realm `plugin:local-llm|unload_model` invoke the worker has no
  // other way to observe (see local-model-provider.ts's `resetLoadedModel`
  // doc comment) — this handler is the reset's only wiring point.
  it("set_prefer_hardware_accelerated_models calls localModelControl.resetLoad when configured", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const settingsStorage = makeFakeSettingsStorage();
    const localModelControl = makeMockLocalModelControl();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", settingsStorage, localModelControl });
    const client = new PiRpcClient(port1 as any);

    await client.setPreferHardwareAcceleratedModels(true);

    expect(localModelControl.resetLoad).toHaveBeenCalledTimes(1);
  });

  it("set_prefer_hardware_accelerated_models does not throw when localModelControl is not configured", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const settingsStorage = makeFakeSettingsStorage();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", settingsStorage });
    const client = new PiRpcClient(port1 as any);

    await expect(client.setPreferHardwareAcceleratedModels(true)).resolves.toBeUndefined();
  });

  // ── speculativeDecoding (MTP) global mode + explicit "Load now" ────────────
  //
  // These assert the RPC server ROUTES to the injected LocalModelControl
  // contract; the module-state side effects of setSpeculativeDecoding etc. are
  // covered in tests/local-model-provider.test.ts against the real control.

  it("set_local_llm_speculative_decoding routes to localModelControl.setSpeculativeDecoding and resetLoad", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const localModelControl = makeMockLocalModelControl();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", localModelControl });
    const client = new PiRpcClient(port1 as any);

    await client.setLocalLlmSpeculativeDecoding("on");

    expect(localModelControl.setSpeculativeDecoding).toHaveBeenCalledWith("on");
    expect(localModelControl.resetLoad).toHaveBeenCalledTimes(1);
  });

  it("load_local_model calls localModelControl.loadEntry and returns its result", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const localModelControl = makeMockLocalModelControl({
      loadEntry: vi.fn().mockResolvedValue({ ok: true, activeBackend: "npu", supportsSpeculativeDecoding: true }),
    });
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", localModelControl });
    const client = new PiRpcClient(port1 as any);

    const result = await client.loadLocalModel("qwen3-0.6b");

    expect(localModelControl.loadEntry).toHaveBeenCalledWith("qwen3-0.6b");
    expect(result).toEqual({ ok: true, activeBackend: "npu", supportsSpeculativeDecoding: true });
  });

  it("load_local_model returns ok:false when localModelControl is not configured", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.loadLocalModel("qwen3-0.6b");

    expect(result).toEqual({ ok: false, error: "load_local_model: localModelControl not configured on RPC server" });
  });

});
