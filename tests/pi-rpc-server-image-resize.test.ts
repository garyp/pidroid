/**
 * Unit tests for the Pi RPC `prompt` command's image-resize path after the
 * Pi 0.80.10 migration: `resizeImage` now takes `(inputBytes: Uint8Array,
 * mimeType: string, opts)` instead of an `ImageContent` object. This test
 * asserts the RPC server decodes the wire image's base64 `data` into real
 * bytes and passes the raw `mimeType` string, and that a null resize result
 * (Photon unavailable) falls back to forwarding the original image.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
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

// A 1x1 transparent PNG, base64-encoded.
const PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

function makeFakeSession() {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-image-resize-test",
    messages: [],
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

describe("prompt command: image resize path", () => {
  beforeEach(() => {
    vi.resetModules();
  });

  it("decodes base64 to bytes before resizing", async () => {
    const calls: Array<{ bytes: unknown; mimeType: unknown }> = [];
    vi.doMock("@earendil-works/pi-coding-agent", async (orig) => ({
      ...(await orig<Record<string, unknown>>()),
      resizeImage: vi.fn(async (bytes: Uint8Array, mimeType: string) => {
        calls.push({ bytes, mimeType });
        return { data: "cmVzaXplZA==", mimeType };
      }),
    }));

    const { createPiRpcServer } = await import("../src/agent/pi-rpc-server");
    const session = makeFakeSession();
    // createPiRpcServer runs applySessionGuards, which replaces session.prompt
    // with a scrubbing wrapper bound to this original mock — keep a direct
    // reference so assertions target the real spy, not the wrapper.
    const promptSpy = session.prompt;
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("describe this image", [
      { type: "image", data: PNG_BASE64, mimeType: "image/png" },
    ]);
    // ack() resolves the client promise before the resize + session.prompt
    // continuation (which starts at the first `await` inside handleCommand)
    // has necessarily run — wait for it explicitly rather than racing.
    await vi.waitFor(() => expect(promptSpy).toHaveBeenCalled());

    expect(calls).toHaveLength(1);
    expect(calls[0].bytes).toBeInstanceOf(Uint8Array);
    expect((calls[0].bytes as Uint8Array).byteLength).toBeGreaterThan(0);
    expect(calls[0].mimeType).toBe("image/png");

    expect(promptSpy).toHaveBeenCalledWith("describe this image", {
      images: [{ type: "image", data: "cmVzaXplZA==", mimeType: "image/png" }],
    });
  });

  it("falls back to the original image when resizeImage returns null", async () => {
    vi.doMock("@earendil-works/pi-coding-agent", async (orig) => ({
      ...(await orig<Record<string, unknown>>()),
      resizeImage: vi.fn(async () => null),
    }));

    const { createPiRpcServer } = await import("../src/agent/pi-rpc-server");
    const session = makeFakeSession();
    const promptSpy = session.prompt;
    const runtime = makeFakeRuntime(session);
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await client.sendPrompt("describe this image", [
      { type: "image", data: PNG_BASE64, mimeType: "image/png" },
    ]);
    await vi.waitFor(() => expect(promptSpy).toHaveBeenCalled());

    expect(promptSpy).toHaveBeenCalledWith("describe this image", {
      images: [{ type: "image", data: PNG_BASE64, mimeType: "image/png" }],
    });
  });
});
