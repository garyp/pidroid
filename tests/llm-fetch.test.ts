import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async () => {
  // Mock the bare minimum of Channel + invoke. The real v2 Channel API has
  // a no-argument constructor and an `onmessage` setter assigned by the
  // caller; we mirror that exactly.
  class FakeChannel<T> {
    onmessage: ((data: T) => void) | undefined;
  }
  return {
    invoke: vi.fn(),
    Channel: FakeChannel,
  };
});

import { invoke, Channel } from "@tauri-apps/api/core";
import { llmFetch } from "../src/agent/llm-fetch";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

describe("llmFetch", () => {
  it("returns a Response built from headers + chunk events", async () => {
    let channel: Channel<any> | undefined;
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      channel = args.onEvent as Channel<any>;
      // Defer event emission until after the invoke promise is awaited.
      queueMicrotask(() => {
        channel!.onmessage!({ kind: "headers", status: 200, headers: { "content-type": "text/event-stream" } });
        channel!.onmessage!({ kind: "chunk", data: Array.from(new TextEncoder().encode("hello ")) });
        channel!.onmessage!({ kind: "chunk", data: Array.from(new TextEncoder().encode("world")) });
        channel!.onmessage!({ kind: "end" });
      });
    });

    const response = await llmFetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: { "x-api-key": "secret" },
      body: JSON.stringify({ ping: 1 }),
    });

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toBe("text/event-stream");

    const text = await response.text();
    expect(text).toBe("hello world");
  });

  it("rejects with the message from an error event", async () => {
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      const ch = args.onEvent as Channel<any>;
      queueMicrotask(() => {
        ch.onmessage!({ kind: "error", message: "boom" });
      });
    });
    await expect(llmFetch("https://api.anthropic.com/x", { method: "GET" })).rejects.toThrow("boom");
  });
});
