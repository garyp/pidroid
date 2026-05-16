import { describe, expect, it } from "vitest";
import { createMockStreamFn } from "../src/agent/mock-llm";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent, PiRpcResponse, PiRpcWireMessage } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";

describe("Pi RPC roundtrip", () => {
  it("sends a prompt command and receives streamed text events back", async () => {
    const { port1, port2 } = createInMemoryChannel();

    // server uses port2
    const server = createPiRpcServer({
      port: port2,
      streamFn: createMockStreamFn(),
    });

    // client uses port1 — collect events and responses
    const received: PiRpcWireMessage[] = [];
    port1.onmessage = ({ data }) => {
      received.push(data as PiRpcWireMessage);
    };

    // send a prompt
    port1.postMessage({
      id: "cmd-1",
      type: "prompt",
      message: "ping",
    });

    // wait for agent_end (or timeout)
    await waitFor(() => received.some((m) => "type" in m && m.type === "agent_end"));

    const response = received.find(
      (m): m is PiRpcResponse => (m as any).type === "response" && (m as any).id === "cmd-1",
    );
    expect(response?.success).toBe(true);

    const textDeltas = received
      .filter((m): m is PiRpcEvent => (m as any).type === "message_update")
      .flatMap((m) => (m.delta.type === "text_delta" ? [m.delta.delta] : []))
      .join("");

    expect(textDeltas).toContain("Hello! You said: ping");

    const agentEnd = received.find(
      (m): m is PiRpcEvent => (m as any).type === "agent_end",
    );
    expect(agentEnd).toBeDefined();

    server.dispose();
  });
});

async function waitFor(predicate: () => boolean, timeoutMs = 5000): Promise<void> {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  throw new Error(`waitFor timed out after ${timeoutMs}ms`);
}
