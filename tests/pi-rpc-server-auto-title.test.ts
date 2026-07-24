/**
 * Unit tests for the `prompt` command's auto-title behavior: the session's
 * first user message is persisted as its stored name (via setSessionName,
 * the same mechanism as an explicit rename), truncated to 40 chars — so
 * every consumer (Chat header, Android notification, exports) can just read
 * sessionName going forward without re-deriving a label on every read (the
 * derive-on-read fallback in SessionTree.tsx/ChatView.tsx stays in place as
 * a safety net for sessions created before this feature existed).
 */
import { describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";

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

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-auto-title-test",
    messages: [],
    sessionName: undefined,
    sessionManager: {
      getLeafId: vi.fn().mockReturnValue("leaf-1"),
      getSessionDir: vi.fn().mockReturnValue("/sessions"),
    },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn().mockResolvedValue(undefined),
    abort: vi.fn().mockResolvedValue(undefined),
    setSessionName: vi.fn(),
    modelRuntime: { getModel: vi.fn().mockReturnValue(undefined) },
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
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

describe("prompt command: auto-title on first message", () => {
  it("persists the first user message as the session name, truncated to 40 chars", async () => {
    const longMessage =
      "This is a fairly long first message that should be truncated at forty characters exactly.";
    const session = makeFakeSession();
    const promptSpy = session.prompt;
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt(longMessage);
    await vi.waitFor(() => expect(promptSpy).toHaveBeenCalled());

    expect(session.setSessionName).toHaveBeenCalledWith(longMessage.slice(0, 40));
    // setSessionName must run before prompt() so the name reflects the
    // session's state as of the very first turn, not a race with the agent.
    const setNameOrder = session.setSessionName.mock.invocationCallOrder[0];
    const promptOrder = promptSpy.mock.invocationCallOrder[0];
    expect(setNameOrder).toBeLessThan(promptOrder);
  });

  it("does not rename an already-named session on a later prompt", async () => {
    const session = makeFakeSession({ sessionName: "Existing Name" });
    const promptSpy = session.prompt;
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("a brand new message");
    await vi.waitFor(() => expect(promptSpy).toHaveBeenCalled());

    expect(session.setSessionName).not.toHaveBeenCalled();
  });

  it("does not retroactively rename an old, already-multi-turn session from a later message", async () => {
    // Regression guard: a session that predates this feature (no stored name,
    // but already has messages from prior turns) must not get renamed from
    // whatever the user happens to type next — that would silently mislabel
    // the session with content from the middle of the conversation instead
    // of its actual first message.
    const session = makeFakeSession({
      messages: [{ role: "user", content: "the real first message from long ago" }],
    });
    const promptSpy = session.prompt;
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("a much later message");
    await vi.waitFor(() => expect(promptSpy).toHaveBeenCalled());

    expect(session.setSessionName).not.toHaveBeenCalled();
  });

  it("skips auto-title for a whitespace-only first message", async () => {
    const session = makeFakeSession();
    const promptSpy = session.prompt;
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("   \n  ");
    await vi.waitFor(() => expect(promptSpy).toHaveBeenCalled());

    expect(session.setSessionName).not.toHaveBeenCalled();
  });
});
