/**
 * Unit tests for the `reload_extensions` Pi RPC command handler.
 *
 * The handler follows upstream pi's reload path: it calls upstream
 * `AgentSession.reload({ beforeSessionStart })` in place (NOT
 * switchSession/newSession), guarded on `currentSession.isIdle`. Loader
 * errors surfaced by `resourceLoader.getExtensions().errors` are re-emitted
 * as `extension_error` events (the reload path itself does not emit them).
 *
 * These tests verify:
 * 1. When the session is not idle, the handler returns { status: "busy" }
 *    and does NOT call session.reload().
 * 2. When the session is idle, the handler calls session.reload(), re-emits
 *    loader errors as extension_error events, and returns
 *    { status: "reloaded", errors }.
 */
import { describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent, ReloadExtensionsResult } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

// ---------------------------------------------------------------------------
// node-fs stub mock (drainWriteBuffer is called unconditionally by the
// reload_extensions handler once past the idle guard).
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

function makeFakeSessionManager() {
  return {
    getLeafId: vi.fn().mockReturnValue("leaf-1"),
    getSessionDir: vi.fn().mockReturnValue("/sessions"),
    fileEntries: [] as Array<{ type: string; message?: { role?: string } }>,
    getEntries: vi.fn().mockReturnValue([]),
    appendCustomEntry: vi.fn(),
    appendCustomMessageEntry: vi.fn(),
  } as any;
}

/**
 * Create a fake AgentSession with a mutable `isIdle` and a `reload` spy.
 * `reload` accepts the upstream `{ beforeSessionStart }` option and — like
 * the real upstream implementation — invokes `beforeSessionStart` so the
 * handler's renderer re-sync path is exercised.
 */
function makeFakeSession(overrides: { isIdle?: boolean } = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: makeFakeSessionManager(),
    subscribe: vi.fn().mockReturnValue(() => {}),
    isIdle: overrides.isIdle ?? true,
    reload: vi.fn().mockImplementation(async (options?: { beforeSessionStart?: () => void | Promise<void> }) => {
      await options?.beforeSessionStart?.();
    }),
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
  } as any;
}

/** Build a `{ session, runtime }` pair for a given idle state. */
function makeFakeReloadRuntime(overrides: { isIdle?: boolean } = {}) {
  const session = makeFakeSession(overrides);
  const runtime = makeFakeRuntime(session);
  return { session, runtime };
}

/** Fake ResourceLoader whose getExtensions() returns the given errors. */
function makeLoader(errors: Array<{ path: string; error: string }>) {
  return {
    getExtensions: vi.fn().mockReturnValue({ extensions: [], errors }),
    getSkills: vi.fn().mockReturnValue({ skills: [], diagnostics: [] }),
  } as any;
}

/** Wait for all pending microtasks to flush. */
function flushMicrotasks(): Promise<void> {
  return new Promise<void>((resolve) => queueMicrotask(resolve));
}

/**
 * Send a `reload_extensions` command on `clientPort` and resolve with the
 * matching `response` result. Chains to any previously-installed onmessage
 * handler so callers can also capture events off the same port.
 */
async function sendReload(clientPort: MessagePort, id = "r1"): Promise<ReloadExtensionsResult> {
  return new Promise((resolve) => {
    const prev = clientPort.onmessage;
    clientPort.onmessage = (ev: MessageEvent) => {
      const { data } = ev;
      if (data?.type === "response" && data.id === id) resolve(data.result as ReloadExtensionsResult);
      if (typeof prev === "function") (prev as (ev: MessageEvent) => void).call(clientPort, ev);
    };
    clientPort.postMessage({ type: "reload_extensions", id });
  });
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("pi-rpc-server: reload_extensions", () => {
  it("returns busy and does NOT reload when a turn is in flight", async () => {
    const { session, runtime } = makeFakeReloadRuntime({ isIdle: false });
    const { port1, port2 } = createInMemoryChannel();

    createPiRpcServer({ port: port1, runtime, resourceLoader: makeLoader([]) });
    await flushMicrotasks();

    const result = await sendReload(port2 as unknown as MessagePort);

    expect(result).toEqual({ status: "busy" });
    expect(session.reload).not.toHaveBeenCalled();
  });

  it("calls session.reload() and re-emits loader errors when idle", async () => {
    const { session, runtime } = makeFakeReloadRuntime({ isIdle: true });
    const loader = makeLoader([
      { path: "resources/extensions/bad.js", error: "refused: extension 'bad' is not approved" },
    ]);
    const { port1, port2 } = createInMemoryChannel();

    const receivedEvents: PiRpcEvent[] = [];
    (port2 as unknown as MessagePort).onmessage = ({ data }: MessageEvent) => {
      if (data && typeof data === "object" && "type" in (data as object) && data.type !== "response") {
        receivedEvents.push(data as PiRpcEvent);
      }
    };

    createPiRpcServer({ port: port1, runtime, resourceLoader: loader });
    await flushMicrotasks();

    const result = await sendReload(port2 as unknown as MessagePort);

    expect(session.reload).toHaveBeenCalledTimes(1);
    expect(session.reload).toHaveBeenCalledWith(
      expect.objectContaining({ beforeSessionStart: expect.any(Function) }),
    );
    expect(result).toMatchObject({
      status: "reloaded",
      errors: [
        { source: "resources/extensions/bad.js", message: "refused: extension 'bad' is not approved" },
      ],
    });

    const extErrors = receivedEvents.filter((e) => e.type === "extension_error");
    expect(extErrors).toHaveLength(1);
    expect(extErrors[0]).toMatchObject({
      type: "extension_error",
      source: "resources/extensions/bad.js",
      message: "refused: extension 'bad' is not approved",
    });
  });
});
