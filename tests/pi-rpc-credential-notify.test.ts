/**
 * Unit tests for the notifyCredentialPersistFailed helper and the
 * credential_persist_failed event pipeline:
 *
 *   notifyCredentialPersistFailed(server, err)
 *     → server.emit({ type: "credential_persist_failed", message })
 *       → PiRpcClient subscriber receives the event
 *         → onCredentialPersistFailed handler fires
 *
 * This test verifies the path that runs when the worker's
 * StrongholdAuthStorageBackend.schedulePersist rejects and the worker calls
 * notifyCredentialPersistFailed. It does not require a real worker or
 * Stronghold — the key invariants are:
 *   1. notifyCredentialPersistFailed calls server.emit with the correct event shape.
 *   2. PiRpcClient.onCredentialPersistFailed delivers the message to subscribers.
 *   3. The message is extracted from Error.message when err is an Error instance.
 *   4. String errors are passed through as-is.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer, notifyCredentialPersistFailed } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { PiRpcClient } from "../src/pi-rpc/client";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

// ---------------------------------------------------------------------------
// Suppress node-fs and @tauri-apps stubs — these tests don't touch the
// session layer, but createPiRpcServer imports from those modules indirectly.
// ---------------------------------------------------------------------------

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array(0)),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

// ---------------------------------------------------------------------------
// Minimal fake session + runtime (same pattern as pi-rpc-sessions.test.ts)
// ---------------------------------------------------------------------------

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-cred-test",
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("notifyCredentialPersistFailed → client subscriber pipeline", () => {
  let session: ReturnType<typeof makeFakeSession>;
  let runtime: ReturnType<typeof makeFakeRuntime>;

  beforeEach(() => {
    session = makeFakeSession();
    runtime = makeFakeRuntime(session);
  });

  it("delivers a credential_persist_failed event with Error.message to a PiRpcClient subscriber", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const received: PiRpcEvent[] = [];
    client.subscribe((ev) => received.push(ev));

    notifyCredentialPersistFailed(server, new Error("disk full"));

    // The in-memory channel delivers via queueMicrotask; flush the queue.
    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const ev = received.find((e) => e.type === "credential_persist_failed") as
      | { type: "credential_persist_failed"; message: string }
      | undefined;
    expect(ev).toBeDefined();
    expect(ev!.message).toBe("disk full");
  });

  it("passes string errors through as the message when err is not an Error instance", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const received: PiRpcEvent[] = [];
    client.subscribe((ev) => received.push(ev));

    notifyCredentialPersistFailed(server, "network timeout");

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    const ev = received.find((e) => e.type === "credential_persist_failed") as
      | { type: "credential_persist_failed"; message: string }
      | undefined;
    expect(ev).toBeDefined();
    expect(ev!.message).toBe("network timeout");
  });

  it("fires the onCredentialPersistFailed helper when the event arrives", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const handler = vi.fn();
    client.onCredentialPersistFailed(handler);

    notifyCredentialPersistFailed(server, new Error("Stronghold write rejected"));

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    expect(handler).toHaveBeenCalledOnce();
    expect(handler).toHaveBeenCalledWith("Stronghold write rejected");
  });

  it("does not deliver the event to subscribers after they unsubscribe", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const handler = vi.fn();
    const unsubscribe = client.onCredentialPersistFailed(handler);
    unsubscribe();

    notifyCredentialPersistFailed(server, new Error("should not arrive"));

    await new Promise<void>((resolve) => queueMicrotask(resolve));

    expect(handler).not.toHaveBeenCalled();
  });
});
