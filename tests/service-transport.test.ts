// Unit tests for service-transport.ts — Phase 6 Task 5d.
//
// Tests the ServiceRpcPort implementation (message routing logic, dispose),
// and verifies the Tauri command wrappers expose the correct interface.
// Uses vitest mocks for @tauri-apps/api/core and @tauri-apps/api/event.

import { describe, expect, it, vi, beforeEach, afterEach, type MockedFunction } from "vitest";

// ── Mock Tauri API ───────────────────────────────────────────────────────────
// We mock at module level so the imports inside service-transport.ts get the
// mocked versions.

const mockInvoke = vi.fn();
const mockListen = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mockInvoke,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: mockListen,
}));

// ── Import under test (after mocks are registered) ───────────────────────────
const {
  createServicePort,
  getAgentServiceStatus,
  startAgentService,
  stopAgentService,
  stopAgentServiceWhenSettled,
  updateAgentNotification,
} = await import("../src/lib/service-transport");

// ─────────────────────────────────────────────────────────────────────────────

describe("createServicePort", () => {
  let unlistenSpy: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    vi.clearAllMocks();
    unlistenSpy = vi.fn();
    // By default, listen() resolves with the unlisten function.
    (mockListen as MockedFunction<typeof mockListen>).mockResolvedValue(unlistenSpy);
    (mockInvoke as MockedFunction<typeof mockInvoke>).mockResolvedValue(undefined);
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("registers a Tauri event listener for agent_bridge_msg", async () => {
    await createServicePort();
    expect(mockListen).toHaveBeenCalledWith(
      "agent_bridge_msg",
      expect.any(Function),
    );
  });

  it("postMessage calls agent_send with JSON-stringified data", async () => {
    const port = await createServicePort();
    const payload = { type: "prompt", message: "hello", id: "cmd-1" };
    port.postMessage(payload);
    // Allow the fire-and-forget Promise to flush through the microtask queue.
    await Promise.resolve();
    expect(mockInvoke).toHaveBeenCalledWith("agent_send", { msg: JSON.stringify(payload) });
  });

  it("delivers agent_bridge_msg events to onmessage handler", async () => {
    let capturedListener: ((event: { payload: string }) => void) | null = null;
    (mockListen as MockedFunction<typeof mockListen>).mockImplementation(
      (_event: string, handler: (event: { payload: string }) => void) => {
        capturedListener = handler;
        return Promise.resolve(unlistenSpy);
      },
    );

    const port = await createServicePort();
    const received: unknown[] = [];
    port.onmessage = ({ data }) => received.push(data);

    // Simulate a message arriving from Rust via the Tauri event.
    const msgPayload = { type: "worker_ready" };
    capturedListener!({ payload: JSON.stringify(msgPayload) });

    expect(received).toHaveLength(1);
    expect(received[0]).toEqual(msgPayload);
  });

  it("does not call onmessage when onmessage is null", async () => {
    let capturedListener: ((event: { payload: string }) => void) | null = null;
    (mockListen as MockedFunction<typeof mockListen>).mockImplementation(
      (_event: string, handler: (event: { payload: string }) => void) => {
        capturedListener = handler;
        return Promise.resolve(unlistenSpy);
      },
    );

    const port = await createServicePort();
    // onmessage is null by default — no throw
    capturedListener!({ payload: JSON.stringify({ type: "session_switched" }) });
    // Just verify no error thrown (vitest would catch it)
    expect(port.onmessage).toBeNull();
  });

  it("dispose() calls the unlisten function", async () => {
    const port = await createServicePort();
    port.dispose();
    expect(unlistenSpy).toHaveBeenCalledOnce();
  });

  it("dispose() is idempotent — second call is a no-op", async () => {
    const port = await createServicePort();
    port.dispose();
    port.dispose();
    expect(unlistenSpy).toHaveBeenCalledOnce();
  });

  it("silently ignores malformed JSON in agent_bridge_msg payload", async () => {
    let capturedListener: ((event: { payload: string }) => void) | null = null;
    (mockListen as MockedFunction<typeof mockListen>).mockImplementation(
      (_event: string, handler: (event: { payload: string }) => void) => {
        capturedListener = handler;
        return Promise.resolve(unlistenSpy);
      },
    );

    const port = await createServicePort();
    const received: unknown[] = [];
    port.onmessage = ({ data }) => received.push(data);

    // Malformed JSON — should not throw.
    capturedListener!({ payload: "{ invalid json" });

    // onmessage should NOT have been called (parse failed).
    expect(received).toHaveLength(0);
  });
});

// ─────────────────────────────────────────────────────────────────────────────

describe("lifecycle command wrappers", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    (mockInvoke as MockedFunction<typeof mockInvoke>).mockResolvedValue(undefined);
  });

  it("getAgentServiceStatus calls get_agent_service_status", async () => {
    const expected = { running: true, agent_ready: false };
    (mockInvoke as MockedFunction<typeof mockInvoke>).mockResolvedValueOnce(expected);

    const result = await getAgentServiceStatus();

    expect(mockInvoke).toHaveBeenCalledWith("get_agent_service_status");
    expect(result).toEqual(expected);
  });

  it("startAgentService calls start_agent_service", async () => {
    await startAgentService();
    expect(mockInvoke).toHaveBeenCalledWith("start_agent_service");
  });

  it("stopAgentService calls stop_agent_service", async () => {
    await stopAgentService();
    expect(mockInvoke).toHaveBeenCalledWith("stop_agent_service");
  });

  it("updateAgentNotification calls update_agent_notification with title and text", async () => {
    await updateAgentNotification("PiDroid agent", "My session");
    expect(mockInvoke).toHaveBeenCalledWith("update_agent_notification", {
      title: "PiDroid agent",
      text: "My session",
    });
  });

  it("updateAgentNotification passes through arbitrary title/text values", async () => {
    await updateAgentNotification("Title", "New session");
    expect(mockInvoke).toHaveBeenCalledWith("update_agent_notification", {
      title: "Title",
      text: "New session",
    });
  });
});

// ─────────────────────────────────────────────────────────────────────────────
// stopAgentServiceWhenSettled — Task 11 gating helper
// ─────────────────────────────────────────────────────────────────────────────

describe("stopAgentServiceWhenSettled", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    (mockInvoke as MockedFunction<typeof mockInvoke>).mockResolvedValue(undefined);
  });

  it("stops immediately (calls stop_agent_service) when already settled", async () => {
    const client = { isSettled: true, onSettled: vi.fn() };

    await stopAgentServiceWhenSettled(client);

    expect(mockInvoke).toHaveBeenCalledWith("stop_agent_service");
    expect(client.onSettled).not.toHaveBeenCalled();
  });

  it("waits for onSettled before stopping when not yet settled", async () => {
    let settledHandler: (() => void) | undefined;
    const unsubscribe = vi.fn();
    const client = {
      isSettled: false,
      onSettled: vi.fn((handler: () => void) => {
        settledHandler = handler;
        return unsubscribe;
      }),
    };

    const promise = stopAgentServiceWhenSettled(client);

    // Not settled yet — stop_agent_service must not have been called.
    await Promise.resolve();
    expect(mockInvoke).not.toHaveBeenCalledWith("stop_agent_service");
    expect(client.onSettled).toHaveBeenCalledOnce();

    // Simulate the agent_settled signal arriving.
    settledHandler!();
    await promise;

    expect(mockInvoke).toHaveBeenCalledWith("stop_agent_service");
    expect(unsubscribe).toHaveBeenCalledOnce();
  });

  it("does not stop the service before agent_settled fires", async () => {
    const client = {
      isSettled: false,
      onSettled: vi.fn().mockReturnValue(vi.fn()),
    };

    void stopAgentServiceWhenSettled(client);
    await Promise.resolve();
    await Promise.resolve();

    expect(mockInvoke).not.toHaveBeenCalled();
  });
});
