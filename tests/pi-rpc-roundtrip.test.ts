import { afterEach, describe, expect, it } from "vitest";
import { createMockStreamFn } from "../src/agent/mock-llm";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import type { PiRpcEvent, PiRpcResponse, PiRpcWireMessage } from "../src/pi-rpc/types";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";
import {
  registerFauxProvider,
  fauxAssistantMessage,
  fauxToolCall,
  streamSimple,
  Type,
} from "@earendil-works/pi-ai";
import type { AgentTool, AgentToolResult } from "@earendil-works/pi-agent-core";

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
      .filter((m): m is PiRpcEvent & { type: "message_update" } => (m as any).type === "message_update")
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

describe("PiRpcClient", () => {
  it("sendPrompt resolves after the response and streams events", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2, streamFn: createMockStreamFn() });

    const client = new PiRpcClient(port1 as any);

    const events: PiRpcEvent[] = [];
    const unsub = client.subscribe((ev) => events.push(ev));

    await client.sendPrompt("pong");
    // wait one more tick for agent_end to flush
    await new Promise((r) => setTimeout(r, 200));

    expect(events.some((e) => e.type === "agent_start")).toBe(true);
    expect(events.some((e) => e.type === "agent_end")).toBe(true);

    const text = events
      .flatMap((e) =>
        e.type === "message_update" && e.delta.type === "text_delta" ? [e.delta.delta] : [],
      )
      .join("");
    expect(text).toContain("pong");

    unsub();
    server.dispose();
  });
});

describe("PiRpcServer tool execution", () => {
  let registration: ReturnType<typeof registerFauxProvider> | null = null;

  afterEach(() => {
    registration?.unregister();
    registration = null;
  });

  it("emits tool_execution_start and tool_execution_end for a tool call", async () => {
    registration = registerFauxProvider({
      api: "tool-test-" + Date.now(),
      models: [{ id: "tool-model" }],
    });
    registration.setResponses([
      fauxAssistantMessage([fauxToolCall("greet", { name: "World" })], { stopReason: "toolUse" }),
      fauxAssistantMessage("Hello, World!"),
    ]);

    const greetTool: AgentTool<any, null> = {
      name: "greet",
      label: "Greet",
      description: "Greet someone",
      parameters: Type.Object({ name: Type.String() }),
      execute: async (_id: string, params: any): Promise<AgentToolResult<null>> => ({
        content: [{ type: "text", text: `Hello, ${params.name}!` }],
        details: null,
      }),
    };

    const model = registration.getModel("tool-model")!;
    const { port1, port2 } = createInMemoryChannel();

    const server = createPiRpcServer({
      port: port2 as any,
      streamFn: (m, c, o) => streamSimple(m, c, o),
      model,
      tools: [greetTool],
    });

    const client = new PiRpcClient(port1 as any);
    const events: PiRpcEvent[] = [];
    const unsub = client.subscribe((evt) => events.push(evt));

    await client.sendPrompt("greet the world");
    await waitFor(() => events.some((e) => e.type === "agent_end"));

    const toolStart = events.find((e) => e.type === "tool_execution_start") as any;
    const toolEnd = events.find((e) => e.type === "tool_execution_end") as any;
    expect(toolStart).toBeDefined();
    expect(toolStart.toolName).toBe("greet");
    expect(toolEnd).toBeDefined();
    expect(toolEnd.isError).toBe(false);

    unsub();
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
